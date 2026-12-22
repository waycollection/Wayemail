//! A message being written: what the composer keeps, and what's sent.

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use mail_builder::{
    MessageBuilder,
    headers::{HeaderType, address::Address, raw::Raw},
};
use mail_parser::MessageParser;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    pub name: String,
    pub address: String,
}

/// Something sent along.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Attached {
    /// Read when it's sent.
    File(PathBuf),
    /// Of a message that's forwarded, or a draft from elsewhere: a copy of ours.
    Bytes { name: String, kind: String, content: String },
}

impl Attached {
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Self::Bytes { name, .. } => name.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Composed {
    pub from: Person,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    pub bcc: Vec<Person>,
    pub subject: String,
    /// As written, in simple HTML.
    pub html: String,
    /// The same without looks.
    pub text: String,
    pub attached: Vec<Attached>,
    /// What it answers or forwards, put under what's written.
    pub quote_html: String,
    pub quote_text: String,
    /// Without its brackets, as the next two.
    pub message_id: String,
    pub answers: String,
    pub references: String,
}

impl Composed {
    /// One nobody has yet.
    pub fn new_id(address: &str) -> String {
        let mut random = [0; 18];
        getrandom::fill(&mut random).expect("the system gives random bytes");
        let place = address.rsplit_once('@').map_or("wayemail.invalid", |(_, place)| place);
        format!("{}@{place}", URL_SAFE_NO_PAD.encode(random))
    }

    pub fn everyone(&self) -> Vec<String> {
        let mut all: Vec<String> = Vec::new();
        for person in self.to.iter().chain(&self.cc).chain(&self.bcc) {
            if !all.iter().any(|known| known.eq_ignore_ascii_case(&person.address)) {
                all.push(person.address.clone());
            }
        }
        all
    }

    /// The message as it's sent. A draft says who it's hidden from others that it's copied to; one
    /// that's sent never does.
    pub fn raw(&self, draft: bool) -> Result<Vec<u8>, String> {
        let list = |people: &[Person]| {
            Address::new_list(people.iter().map(|person| address(person)).collect())
        };
        let mut message = MessageBuilder::new()
            .from(address(&self.from))
            .subject(self.subject.replace(['\r', '\n'], " "))
            .message_id(self.message_id.clone());
        if !self.to.is_empty() {
            message = message.to(list(&self.to));
        }
        if !self.cc.is_empty() {
            message = message.cc(list(&self.cc));
        }
        if draft && !self.bcc.is_empty() {
            message = message.bcc(list(&self.bcc));
        }
        let ids = |ids: &str| -> String {
            let safe = |letter: char| !letter.is_whitespace() && !letter.is_control() && !matches!(letter, '<' | '>');
            ids.split_whitespace()
                .map(|id| format!("<{}>", id.chars().filter(|letter| safe(*letter)).collect::<String>()))
                .collect::<Vec<_>>()
                .join("\r\n ")
        };
        if !self.answers.trim().is_empty() {
            message = message.header("In-Reply-To", HeaderType::Raw(Raw::new(ids(&self.answers))));
            let references = format!("{} {}", self.references, self.answers);
            message = message.header("References", HeaderType::Raw(Raw::new(ids(&references))));
        }
        let mut text = self.text.clone();
        if !self.quote_text.is_empty() {
            text.push_str("\n\n");
            text.push_str(&self.quote_text);
        }
        message = message.text_body(text);
        if !self.html.is_empty() || !self.quote_html.is_empty() {
            message = message.html_body(format!("<div dir=\"auto\">{}</div>{}", self.html, self.quote_html));
        }
        for attached in &self.attached {
            let (kind, name, bytes) = match attached {
                Attached::File(path) => {
                    let bytes = std::fs::read(path).map_err(|error| format!("{} can't be read: {error}", attached.name()))?;
                    (kind_of(&attached.name()).to_owned(), attached.name(), bytes)
                }
                Attached::Bytes { name, kind, content } => {
                    let bytes = URL_SAFE_NO_PAD.decode(content).map_err(|_| format!("{name} is broken"))?;
                    (kind.clone(), name.clone(), bytes)
                }
            };
            message = message.attachment(kind, name, bytes);
        }
        message.write_to_vec().map_err(|error| error.to_string())
    }

    /// Goes on with a message that was written elsewhere.
    pub fn read(raw: &[u8]) -> Option<Self> {
        let parsed = MessageParser::default().parse(raw)?;
        let message = parsed.root();
        let people = |list: Option<mail_parser::AddressList<'_>>| -> Vec<Person> {
            list.into_iter()
                .flat_map(|list| {
                    list.mailboxes()
                        .filter_map(|mailbox| {
                            Some(Person { name: mailbox.name().unwrap_or_default().into(), address: mailbox.address()?.into() })
                        })
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        let attached = message.attachments().map(|part| Attached::Bytes {
            name: part.attachment_name().unwrap_or("attachment").into(),
            kind: part.content_type().map_or("application/octet-stream".into(), |kind| {
                format!("{}/{}", kind.ctype(), kind.subtype().unwrap_or("octet-stream"))
            }),
            content: URL_SAFE_NO_PAD.encode(part.decoded()),
        });
        let header = |name: &str| -> String {
            let raw = String::from_utf8_lossy(raw);
            let head = raw.split("\r\n\r\n").next().unwrap_or_default().replace("\r\n ", " ").replace("\r\n\t", " ");
            let line = head.lines().find_map(|line| {
                let (known, value) = line.split_once(':')?;
                known.eq_ignore_ascii_case(name).then(|| value.trim().replace(['<', '>'], ""))
            });
            line.unwrap_or_default()
        };
        Some(Self {
            from: people(message.from()).into_iter().next().unwrap_or_default(),
            to: people(message.to()),
            cc: people(message.cc()),
            bcc: people(message.bcc()),
            subject: message.subject().unwrap_or_default().into(),
            html: message.html_bodies().collect::<Vec<_>>().join("\n"),
            text: message.text_bodies().collect::<Vec<_>>().join("\n").trim_end().into(),
            attached: attached.collect(),
            quote_html: String::new(),
            quote_text: String::new(),
            message_id: header("Message-ID"),
            answers: header("In-Reply-To"),
            references: header("References"),
        })
    }

    pub fn to_content(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn from_content(content: &str) -> Option<Self> {
        serde_json::from_str(content).ok()
    }

    /// Whether there's anything in it worth keeping.
    pub fn is_empty(&self) -> bool {
        self.to.is_empty()
            && self.cc.is_empty()
            && self.bcc.is_empty()
            && self.subject.trim().is_empty()
            && self.text.trim().is_empty()
            && self.attached.is_empty()
    }
}

fn address(person: &Person) -> Address<'static> {
    let name = person.name.replace(['\r', '\n'], " ").trim().to_owned();
    let name = (!name.is_empty() && name != person.address).then_some(name);
    Address::new_address(name, person.address.replace(['\r', '\n', '<', '>'], ""))
}

/// A file's kind, by its name.
fn kind_of(name: &str) -> &'static str {
    let end = name.rsplit_once('.').map(|(_, end)| end.to_ascii_lowercase()).unwrap_or_default();
    match end.as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "heic" => "image/heic",
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "ics" => "text/calendar",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// Text as it can stand in HTML.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The subject of an answer, or with `Fwd:` of what's forwarded. One that has that already keeps it.
pub fn reply_subject(subject: &str, start: &str) -> String {
    let subject = subject.trim();
    let has = subject.get(..start.len()).is_some_and(|begins| begins.eq_ignore_ascii_case(start));
    if has { subject.into() } else { format!("{start} {subject}").trim_end().into() }
}

/// People as they're typed: `Lina <lina@example.com>, omar@example.com`. What isn't an address is
/// given back.
pub fn read_people(typed: &str) -> (Vec<Person>, Vec<String>) {
    let (mut people, mut wrong) = (Vec::new(), Vec::new());
    let (mut parts, mut part, mut quoted) = (Vec::new(), String::new(), false);
    for letter in typed.chars() {
        match letter {
            '"' => quoted = !quoted,
            ',' | ';' | '\n' if !quoted => parts.push(std::mem::take(&mut part)),
            letter => part.push(letter),
        }
    }
    parts.push(part);
    for part in parts {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (name, address) = match part.split_once('<') {
            Some((name, rest)) => (name.trim(), rest.trim_end_matches('>').trim()),
            None => ("", part),
        };
        if is_address(address) {
            people.push(Person { name: name.into(), address: address.into() });
        } else {
            wrong.push(part.to_owned());
        }
    }
    (people, wrong)
}

fn is_address(text: &str) -> bool {
    let bad = |letter: char| letter.is_whitespace() || letter.is_control() || matches!(letter, '<' | '>' | ',' | ';' | '(' | ')' | '"');
    match text.rsplit_once('@') {
        Some((who, place)) => {
            !who.is_empty()
                && !text.contains(bad)
                && !who.contains('@')
                && place.contains('.')
                && place.split('.').all(|part| !part.is_empty() && !part.starts_with('-'))
        }
        None => false,
    }
}
