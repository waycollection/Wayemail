//! What's asked of Gmail.

use crate::{
    Changed, Client, ImapError, Mailbox, Result, Selected,
    client::Names,
    parse::{Value, values},
};
use base64::{Engine as _, alphabet, engine::GeneralPurpose, engine::general_purpose::NO_PAD};
use mail_parser::MessageParser;
use std::io::{Read, Write};
use wayemail_store::{Action, Folder, Header, Recipient};

/// What's read of a message's head.
pub const FIELDS: &str =
    "FROM TO CC SUBJECT MESSAGE-ID IN-REPLY-TO REFERENCES REPLY-TO LIST-UNSUBSCRIBE LIST-ID PRECEDENCE";

/// Text as an argument.
pub fn quote(text: &str) -> Result<String> {
    if text.contains(['\r', '\n', '\0']) {
        return Err(ImapError::Protocol("a line break in a name".into()));
    }
    Ok(format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")))
}

/// A label's name: IMAP writes other than ASCII in a UTF-7 of its own (RFC 3501, 5.1.3).
pub fn decode_label(text: &[u8]) -> String {
    let text = String::from_utf8_lossy(text);
    let mut name = String::with_capacity(text.len());
    let mut rest = text.as_ref();
    while let Some((before, after)) = rest.split_once('&') {
        name.push_str(before);
        let decoded = after.split_once('-').and_then(|(coded, after)| Some((decode_utf7(coded)?, after)));
        if let Some((decoded, after)) = decoded {
            name.push_str(&decoded);
            rest = after;
        } else {
            name.push('&');
            rest = after;
        }
    }
    name + rest
}

fn decode_utf7(coded: &str) -> Option<String> {
    if coded.is_empty() {
        return Some("&".into());
    }
    let bytes = GeneralPurpose::new(&alphabet::IMAP_MUTF7, NO_PAD).decode(coded).ok()?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|two| u16::from_be_bytes([two[0], two[1]])).collect();
    String::from_utf16(&units).ok()
}

/// The other way: a label's name as IMAP has it.
pub fn encode_label(name: &str) -> String {
    // Gmail's own labels start with a backslash and are words.
    let mut coded = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(first) = rest.chars().next() {
        let plain = |letter: char| (' '..='~').contains(&letter);
        let length = rest.find(|letter: char| plain(letter) != plain(first)).unwrap_or(rest.len());
        let (run, after) = rest.split_at(length);
        if plain(first) {
            coded.push_str(&run.replace('&', "&-"));
        } else {
            let bytes: Vec<u8> = run.encode_utf16().flat_map(u16::to_be_bytes).collect();
            coded.push('&');
            coded.push_str(&GeneralPurpose::new(&alphabet::IMAP_MUTF7, NO_PAD).encode(bytes));
            coded.push('-');
        }
        rest = after;
    }
    coded
}

/// What an answer such as `12 FETCH (UID 4 ...)` says, by name.
struct Fetched(Vec<Value>);

impl Fetched {
    fn read(answer: &[u8]) -> Option<Self> {
        let mut values = values(answer).into_iter();
        values.next()?;
        if !values.next()?.is("FETCH") {
            return None;
        }
        match values.next()? {
            Value::List(items) => Some(Self(items)),
            _ => None,
        }
    }

    fn get(&self, name: &str) -> Option<&Value> {
        self.0.chunks_exact(2).find(|two| two[0].is(name)).map(|two| &two[1])
    }

    fn number<T: std::str::FromStr>(&self, name: &str) -> Option<T> {
        self.get(name)?.number()
    }

    fn has_flag(&self, flag: &str) -> bool {
        self.get("FLAGS").is_some_and(|flags| flags.list().iter().any(|value| value.is(flag)))
    }

    fn labels(&self) -> Vec<String> {
        let labels = self.get("X-GM-LABELS").map_or(&[][..], Value::list);
        labels
            .iter()
            .map(|label| match decode_label(label.bytes()) {
                // It has been called both.
                drafts if drafts == "\\Drafts" => "\\Draft".into(),
                label => label,
            })
            .collect()
    }

    fn header(&self) -> Option<Header> {
        let mut header = Header {
            msgid: self.number("X-GM-MSGID")?,
            thrid: self.number("X-GM-THRID")?,
            uid: self.number("UID")?,
            date: self.get("INTERNALDATE").and_then(|date| read_date(date.bytes())).unwrap_or_default(),
            size: self.number("RFC822.SIZE").unwrap_or_default(),
            seen: self.has_flag("\\Seen"),
            starred: self.has_flag("\\Flagged"),
            labels: self.labels(),
            has_attachment: self.get("BODYSTRUCTURE").is_some_and(has_attachment),
            ..Default::default()
        };
        let head = self.0.chunks_exact(2).find(|two| two[0].bytes().starts_with(b"BODY[HEADER"));
        if let Some(message) = head.and_then(|two| MessageParser::default().parse(two[1].bytes())) {
            header.subject = message.subject().unwrap_or_default().trim().into();
            if let Some(from) = message.from().and_then(|from| from.first()) {
                header.from_name = from.name().unwrap_or_default().trim().into();
                header.from_address = from.address().unwrap_or_default().trim().into();
            }
            if let Some(to) = message.to() {
                let names = to.mailboxes().filter_map(|to| to.name().or(to.address()));
                header.to = names.map(str::trim).collect::<Vec<_>>().join(", ");
            }
            for (list, copied) in [(message.to(), false), (message.cc(), true)] {
                let people = list.into_iter().flat_map(|list| list.mailboxes().collect::<Vec<_>>());
                header.recipients.extend(people.filter_map(|person| {
                    Some(Recipient {
                        name: person.name().unwrap_or_default().trim().into(),
                        address: person.address()?.trim().into(),
                        copied,
                    })
                }));
            }
        }
        if let Some(two) = head {
            let fields = fields(two[1].bytes());
            let field = |name: &str| fields.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str());
            let ids = |name: &str| {
                let ids = field(name).unwrap_or_default().split(['<', '>', ' ', '\t', ',']);
                ids.filter(|id| id.contains('@')).collect::<Vec<_>>().join(" ")
            };
            header.message_id = ids("Message-ID").split(' ').next().unwrap_or_default().into();
            header.refs = match ids("References") {
                refs if refs.is_empty() => ids("In-Reply-To"),
                refs => refs,
            };
            header.unsubscribe = field("List-Unsubscribe").unwrap_or_default().into();
            let precedence = field("Precedence").unwrap_or_default().trim().to_ascii_lowercase();
            header.bulk = !header.unsubscribe.is_empty() || field("List-ID").is_some() || matches!(precedence.as_str(), "bulk" | "list" | "junk");
            header.reply_to = field("Reply-To").map(addresses).unwrap_or_default();
        }
        Some(header)
    }
}

/// A head's fields, each with its value on one line.
fn fields(head: &[u8]) -> Vec<(String, String)> {
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in String::from_utf8_lossy(head).lines() {
        if line.starts_with([' ', '\t']) {
            if let Some((_, value)) = fields.last_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
        } else if let Some((name, value)) = line.split_once(':') {
            fields.push((name.trim().into(), value.trim().into()));
        }
    }
    fields
}

/// Whether a `BODYSTRUCTURE` has something attached, not only pictures within the text.
fn has_attachment(part: &Value) -> bool {
    let fields = part.list();
    match fields.first() {
        // Parts of a multipart come first, as lists.
        Some(Value::List(_)) => fields.iter().take_while(|field| matches!(field, Value::List(_))).any(has_attachment),
        Some(kind) => {
            let placed = |how: &str| {
                fields.iter().any(|field| field.list().first().is_some_and(|word| matches!(word, Value::Text(_)) && word.is(how)))
            };
            let within = ["TEXT", "IMAGE"].iter().any(|within| kind.is(within));
            placed("ATTACHMENT") || !(within || placed("INLINE"))
        }
        None => false,
    }
}

/// `22-Dec-2026 01:30:05 +0200`, in seconds since 1970.
fn read_date(text: &[u8]) -> Option<i64> {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let text = std::str::from_utf8(text).ok()?;
    let mut parts = text.split_ascii_whitespace();
    let mut date = parts.next()?.split('-');
    let day: i64 = date.next()?.parse().ok()?;
    let name = date.next()?;
    let month = MONTHS.iter().position(|month| month.eq_ignore_ascii_case(name))? as i64 + 1;
    let year: i64 = date.next()?.parse().ok().filter(|year| (0..=9999).contains(year))?;
    let mut time = parts.next()?.split(':').map(|part| part.parse::<i64>().ok());
    let seconds = time.next()?? * 3600 + time.next()?? * 60 + time.next()??;
    let zone: i64 = parts.next()?.parse().ok()?;
    let ahead = zone / 100 * 3600 + zone % 100 * 60;
    // Days since 1970, counting years from March, so that leap days come last.
    let year = if month <= 2 { year - 1 } else { year };
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = 365 * year + year / 4 - year / 100 + year / 400 + of_year - 719_468;
    Some(days * 86_400 + seconds - ahead)
}

impl<S: Read + Write> Client<S> {
    /// The folders' names, found by what they're for.
    fn names(&mut self) -> Result<Names> {
        if let Some(names) = &self.names {
            return Ok(names.clone());
        }
        let mut names = Names::default();
        for answer in self.command("LIST \"\" \"*\"")? {
            let values = values(&answer);
            let [list, attributes, _, name, ..] = values.as_slice() else {
                continue;
            };
            let has = |what: &str| attributes.list().iter().any(|attribute| attribute.is(what));
            if !list.is("LIST") {
                continue;
            }
            for (attribute, place) in [
                ("\\All", &mut names.all),
                ("\\Junk", &mut names.spam),
                ("\\Trash", &mut names.trash),
                ("\\Drafts", &mut names.drafts),
            ] {
                if has(attribute) {
                    *place = Some(name.bytes().to_vec());
                }
            }
        }
        self.names = Some(names.clone());
        Ok(names)
    }

    /// Opens a folder unless it's the one that is.
    fn go(&mut self, folder: Folder) -> Result<()> {
        if self.opened == Some(folder) {
            return Ok(());
        }
        let known = self.validity.get(&folder).copied();
        match self.open(folder)? {
            None => Err(ImapError::Refused(format!("{folder:?} is hidden from IMAP in Gmail's settings"))),
            // Its numbers mean other messages now: begun again, all of it.
            Some(now) if known.is_some_and(|known| known != now.uidvalidity) => {
                self.opened = None;
                Err(ImapError::Disconnected)
            }
            Some(_) => Ok(()),
        }
    }

    fn fetch(&mut self, command: &str) -> Result<impl Iterator<Item = Fetched> + use<S>> {
        Ok(self.command(command)?.into_iter().filter_map(|answer| Fetched::read(&answer)))
    }
}

/// The addresses among people as a header has them, with `, ` between.
pub(crate) fn addresses(people: &str) -> String {
    let words = people.split(['<', '>', ' ', ',', ';', '\t']);
    // `"me@work" <me@x.org>`: a name isn't one.
    let found: Vec<&str> = words.filter(|word| word.contains('@') && !word.contains(['"', '\'', '(', ')'])).collect();
    found.join(", ")
}

/// Numbers as IMAP writes many: `1:3,7`.
fn set(uids: &[u32]) -> String {
    let mut uids = uids.to_vec();
    uids.sort_unstable();
    let runs = uids.chunk_by(|one, next| next - one <= 1).map(|run| match run {
        [first, .., last] if first != last => format!("{first}:{last}"),
        run => run[0].to_string(),
    });
    runs.collect::<Vec<_>>().join(",")
}

fn name(folder: &[u8]) -> Result<String> {
    quote(&String::from_utf8_lossy(folder))
}

impl<S: Read + Write> Mailbox for Client<S> {
    fn open(&mut self, folder: Folder) -> Result<Option<Selected>> {
        let names = self.names()?;
        let found = match folder {
            Folder::AllMail => Some(names.all.ok_or_else(|| {
                ImapError::Refused("All Mail is hidden. Turn on \"Show in IMAP\" for it in Gmail's label settings".into())
            })?),
            Folder::Spam => names.spam,
            Folder::Trash => names.trash,
        };
        let Some(found) = found else {
            return Ok(None);
        };
        self.opened = None;
        let mut selected = Selected::default();
        for answer in self.command(&format!("SELECT {} (CONDSTORE)", name(&found)?))? {
            let text = String::from_utf8_lossy(&answer);
            let code = |code: &str| {
                let (_, after) = text.split_once(&format!("[{code} "))?;
                after.split(']').next()?.trim().parse::<u64>().ok()
            };
            let small = |number: u64| u32::try_from(number).unwrap_or_default();
            if let Some(number) = code("UIDVALIDITY") {
                selected.uidvalidity = small(number);
            } else if let Some(number) = code("UIDNEXT") {
                selected.uidnext = small(number);
            } else if let Some(number) = code("HIGHESTMODSEQ") {
                selected.modseq = number;
            } else if let Some(count) = text.trim_end().strip_suffix(" EXISTS") {
                selected.exists = count.parse().unwrap_or_default();
            }
        }
        if selected.uidvalidity == 0 || selected.uidnext == 0 {
            return Err(ImapError::Protocol("a folder opened without its numbers".into()));
        }
        self.opened = Some(folder);
        self.validity.insert(folder, selected.uidvalidity);
        Ok(Some(selected))
    }

    fn headers(&mut self, folder: Folder, from: u32, to: u32) -> Result<Vec<Header>> {
        self.go(folder)?;
        let command = format!(
            "UID FETCH {from}:{to} (UID X-GM-MSGID X-GM-THRID X-GM-LABELS FLAGS INTERNALDATE RFC822.SIZE \
             BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS ({FIELDS})])"
        );
        Ok(self.fetch(&command)?.filter_map(|fetched| fetched.header()).collect())
    }

    fn body(&mut self, folder: Folder, uid: u32) -> Result<Option<Vec<u8>>> {
        self.go(folder)?;
        let mut found = self.fetch(&format!("UID FETCH {uid} (UID BODY.PEEK[])"))?;
        Ok(found.find_map(|fetched| match fetched.get("BODY[]")? {
            Value::Text(body) => Some(body.clone()),
            _ => None,
        }))
    }

    fn changed_since(&mut self, folder: Folder, modseq: u64) -> Result<Vec<Changed>> {
        self.go(folder)?;
        let command = format!("UID FETCH 1:* (UID FLAGS X-GM-LABELS) (CHANGEDSINCE {modseq})");
        Ok(self
            .fetch(&command)?
            .filter_map(|fetched| {
                fetched.get("X-GM-LABELS")?;
                Some(Changed {
                    uid: fetched.number("UID")?,
                    seen: fetched.has_flag("\\Seen"),
                    starred: fetched.has_flag("\\Flagged"),
                    labels: fetched.labels(),
                })
            })
            .collect())
    }

    fn all_uids(&mut self, folder: Folder) -> Result<Vec<u32>> {
        self.go(folder)?;
        let answers = self.command("UID SEARCH ALL")?;
        let found = answers.iter().filter_map(|answer| answer.strip_prefix(b"SEARCH"));
        let mut uids: Vec<u32> = found.flat_map(values).filter_map(|uid| uid.number()).collect();
        uids.sort_unstable();
        Ok(uids)
    }

    fn apply(&mut self, folder: Folder, uids: &[u32], action: &Action) -> Result<()> {
        let uid = set(uids);
        let names = self.names()?;
        self.go(folder)?;
        let sign = |on: bool| if on { '+' } else { '-' };
        let to = |place: Option<Vec<u8>>, what: &str| {
            let place = place.ok_or_else(|| ImapError::Refused(format!("{what} is hidden from IMAP in Gmail's settings")))?;
            Ok(format!("UID MOVE {uid} {}", name(&place)?))
        };
        let command = match action {
            Action::Archive => format!("UID STORE {uid} -X-GM-LABELS.SILENT (\\Inbox)"),
            Action::Inbox if folder == Folder::AllMail => format!("UID STORE {uid} +X-GM-LABELS.SILENT (\\Inbox)"),
            Action::Inbox => format!("UID MOVE {uid} \"INBOX\""),
            Action::Star(on) => format!("UID STORE {uid} {}FLAGS.SILENT (\\Flagged)", sign(*on)),
            Action::Read(on) => format!("UID STORE {uid} {}FLAGS.SILENT (\\Seen)", sign(*on)),
            Action::Label(label, on) => {
                format!("UID STORE {uid} {}X-GM-LABELS.SILENT ({})", sign(*on), quote(&encode_label(label))?)
            }
            Action::Delete => to(names.trash, "Trash")?,
            Action::Spam => to(names.spam, "Spam")?,
        };
        self.command(&command).map(|_| ())
    }

    fn search(&mut self, folder: Folder, words: &str) -> Result<Vec<u32>> {
        self.go(folder)?;
        // As a literal: the words may be in any script.
        let answers = self.literal("UID SEARCH CHARSET UTF-8 X-GM-RAW", words.as_bytes())?;
        let found = answers.iter().filter_map(|answer| answer.strip_prefix(b"SEARCH"));
        Ok(found.flat_map(values).filter_map(|uid| uid.number()).collect())
    }

    fn put_draft(&mut self, raw: &[u8], before: Option<(u32, u32)>) -> Result<Option<(u32, u32)>> {
        let hidden = || ImapError::Refused("Drafts is hidden from IMAP in Gmail's settings".into());
        let drafts = self.names()?.drafts.ok_or_else(hidden)?;
        let copy = self.append(&format!("APPEND {} (\\Draft \\Seen)", name(&drafts)?), raw)?;
        // Only once the new one is there.
        if let Some(before) = before {
            self.remove_draft(before)?;
        }
        Ok(copy)
    }

    fn remove_draft(&mut self, (validity, uid): (u32, u32)) -> Result<()> {
        let Some(drafts) = self.names()?.drafts else {
            return Ok(());
        };
        self.opened = None;
        let answers = self.command(&format!("SELECT {}", name(&drafts)?))?;
        // Renumbered since: that number is another's now.
        let same = answers.iter().any(|answer| String::from_utf8_lossy(answer).contains(&format!("[UIDVALIDITY {validity}]")));
        if same {
            self.command(&format!("UID STORE {uid} +FLAGS.SILENT (\\Deleted)"))?;
            self.command(&format!("UID EXPUNGE {uid}"))?;
        }
        Ok(())
    }
}
