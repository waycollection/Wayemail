//! Finding mail kept here, asked for as in Gmail: `from:lina has:attachment before:2026/12/01
//! "exact words" -not`.

use crate::{
    Folder, Header, Result, Store,
    messages::{id, read_id},
};
use rusqlite::{Connection, OptionalExtension as _, params, types::Value};

/// What's looked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    /// For the index, in its own way of writing. Nothing if only what follows is asked for.
    pub words: String,
    pub unread: Option<bool>,
    pub starred: bool,
    pub important: bool,
    pub attachment: bool,
    pub subscriptions: Option<bool>,
    /// Labels it has, by Gmail's names, and those it hasn't.
    pub labels: Vec<String>,
    pub without: Vec<String>,
    pub before: Option<i64>,
    pub after: Option<i64>,
    pub larger: Option<u32>,
    pub smaller: Option<u32>,
    pub folder: Folder,
}

/// Seconds since 1970 at the start of a day, as `2026/12/22` or `2026-12-22`.
fn day(text: &str) -> Option<i64> {
    let mut parts = text.split(['/', '-']).map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    Some((365 * year + year / 4 - year / 100 + year / 400 + of_year - 719_468) * 86_400)
}

fn bytes(text: &str) -> Option<u32> {
    let text = text.to_ascii_lowercase();
    let digits = text.trim_end_matches(|letter: char| letter.is_ascii_alphabetic());
    let number: f64 = digits.parse().ok()?;
    let unit = match &text[digits.len()..] {
        "" | "b" => 1.,
        "k" | "kb" => 1024.,
        "m" | "mb" => 1024. * 1024.,
        _ => return None,
    };
    Some((number * unit).clamp(0., f64::from(u32::MAX)) as u32)
}

impl Query {
    /// Reads what was typed. `now` is for `newer_than:7d`, and `offset` how far the user's clock
    /// is ahead of the one days are counted by here.
    pub fn read(typed: &str, now: i64, offset: i64) -> Self {
        let mut query = Self::default();
        let mut words: Vec<String> = Vec::new();
        let mut nots: Vec<String> = Vec::new();
        for (word, exact) in parts(typed) {
            let (not, word) = match word.strip_prefix('-') {
                Some(rest) if !rest.is_empty() && !exact => (true, rest),
                _ => (false, word.as_str()),
            };
            let (name, value) = match word.split_once(':') {
                Some((name, value)) if !exact => (name.to_ascii_lowercase(), value.trim_matches('"')),
                _ => (String::new(), word),
            };
            let column = match name.as_str() {
                "from" => Some("sender"),
                "to" | "cc" => Some("recipients"),
                "subject" => Some("subject"),
                "filename" => Some("attachments"),
                _ => None,
            };
            if let Some(column) = column {
                if let Some(term) = term(value, false) {
                    (if not { &mut nots } else { &mut words }).push(format!("{column} : ({term})"));
                }
                continue;
            }
            let age = |value: &str| {
                let split = value.len().checked_sub(1).filter(|at| value.is_char_boundary(*at))?;
                let days: i64 = value[..split].parse().ok()?;
                let each = match &value[split..] {
                    "d" => 1,
                    "m" => 30,
                    "y" => 365,
                    _ => return None,
                };
                Some(now - days.checked_mul(each * 86_400)?)
            };
            match (name.as_str(), value.to_ascii_lowercase().as_str()) {
                ("is", "unread") => query.unread = Some(!not),
                ("is", "read") => query.unread = Some(not),
                ("is", "starred") => query.starred = true,
                ("is", "important") => query.important = true,
                ("has", "attachment") => query.attachment = true,
                ("is", "subscription") | ("category", "promotions" | "updates" | "forums") => {
                    query.subscriptions = Some(!not);
                }
                ("in", "inbox") => (if not { &mut query.without } else { &mut query.labels }).push("\\Inbox".into()),
                ("in", "sent") => query.labels.push("\\Sent".into()),
                ("in", "drafts" | "draft") => query.labels.push("\\Draft".into()),
                ("in", "spam") => query.folder = Folder::Spam,
                ("in", "trash") => query.folder = Folder::Trash,
                ("in", "anywhere") => {}
                ("label", _) => (if not { &mut query.without } else { &mut query.labels }).push(value.into()),
                ("before" | "older", _) => query.before = day(value).map(|day| day - offset).or(query.before),
                ("after" | "newer", _) => query.after = day(value).map(|day| day - offset).or(query.after),
                ("older_than", value) => query.before = age(value).or(query.before),
                ("newer_than", value) => query.after = age(value).or(query.after),
                ("larger" | "size", value) => query.larger = bytes(value),
                ("smaller", value) => query.smaller = bytes(value),
                // Not one of those: as it was written.
                _ => {
                    if let Some(term) = term(word, exact) {
                        (if not { &mut nots } else { &mut words }).push(term);
                    }
                }
            }
        }
        // The last word may not be finished: what begins with it counts.
        if let Some(last) = words.last_mut()
            && last.ends_with('"')
            && !typed.ends_with(char::is_whitespace)
            && !typed.ends_with('"')
        {
            last.push('*');
        } else if let Some(last) = words.last_mut()
            && last.ends_with("\")")
            && !typed.ends_with(char::is_whitespace)
            && !typed.ends_with('"')
        {
            last.insert(last.len() - 1, '*');
        }
        query.words = words.join(" AND ");
        if !nots.is_empty() {
            // Only leaving out: from everything, which the index can't be asked for.
            query.words = match query.words.as_str() {
                "" => String::new(),
                words => format!("({words}) NOT ({})", nots.join(" OR ")),
            };
        }
        query
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// What was typed, in parts: words, and what's in quotes as one. Whether it's only quotes.
fn parts(typed: &str) -> Vec<(String, bool)> {
    let mut parts = Vec::new();
    let (mut part, mut quoted, mut whole) = (String::new(), false, false);
    for letter in typed.chars() {
        match letter {
            '"' | '“' | '”' => {
                if part.is_empty() && !quoted {
                    whole = true;
                } else if !whole {
                    part.push('"');
                }
                quoted = !quoted;
                if !quoted && whole {
                    parts.push((std::mem::take(&mut part), true));
                    whole = false;
                }
            }
            letter if letter.is_whitespace() && !quoted => {
                if !part.is_empty() {
                    parts.push((std::mem::take(&mut part), false));
                }
            }
            letter => part.push(letter),
        }
    }
    if !part.is_empty() {
        parts.push((part, whole));
    }
    parts
}

/// Words for the index, quoted so that nothing in them is read as its own language. Exact ones stay
/// next to one another.
fn term(text: &str, exact: bool) -> Option<String> {
    let clean: String = text.chars().map(|letter| if letter.is_alphanumeric() { letter } else { ' ' }).collect();
    let words: Vec<&str> = clean.split_whitespace().collect();
    if words.is_empty() {
        return None;
    }
    // `lina@example.com` is three words in the index, next to one another too.
    let _ = exact;
    Some(format!("\"{}\"", words.join(" ")))
}

pub(crate) fn index_header(db: &Connection, header: &Header) -> Result<()> {
    // What it says doesn't change, and its text is in there already.
    let known = db.prepare_cached("SELECT 1 FROM search WHERE rowid = ?1")?.exists([id(header.msgid)])?;
    if known {
        return Ok(());
    }
    let to = header.recipients.iter().map(|to| format!("{} {}", to.name, to.address)).collect::<Vec<_>>().join(" ");
    db.prepare_cached("INSERT INTO search (rowid, subject, sender, recipients, body, attachments) VALUES (?1, ?2, ?3, ?4, '', '')")?
        .execute(params![
            id(header.msgid),
            header.subject,
            format!("{} {}", header.from_name, header.from_address),
            if to.is_empty() { &header.to } else { &to },
        ])?;
    Ok(())
}

pub(crate) fn index_body(db: &Connection, msgid: u64, text: &str, attachments: &str) -> Result<()> {
    // The index doesn't keep what it was given: all of it goes in again.
    let found: Option<(String, String, String)> = db
        .prepare_cached("SELECT subject, from_name || ' ' || from_address, to_whom FROM messages WHERE msgid = ?1")?
        .query_row([id(msgid)], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional()?;
    let Some((subject, sender, to)) = found else {
        return Ok(());
    };
    let recipients: Vec<String> = db
        .prepare_cached("SELECT name || ' ' || address FROM addresses WHERE msgid = ?1 AND role > 0")?
        .query_map([id(msgid)], |row| row.get(0))?
        .collect::<Result<_>>()?;
    let recipients = if recipients.is_empty() { to } else { recipients.join(" ") };
    // Nobody looks for a word that far into a log file.
    let text = &text[..text.floor_char_boundary(200_000)];
    db.prepare_cached("DELETE FROM search WHERE rowid = ?1")?.execute([id(msgid)])?;
    db.prepare_cached("INSERT INTO search (rowid, subject, sender, recipients, body, attachments) VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?
        .execute(params![id(msgid), subject, sender, recipients, text, attachments])?;
    db.prepare_cached("UPDATE messages SET indexed = 1 WHERE msgid = ?1")?.execute([id(msgid)])?;
    Ok(())
}

impl Store {
    /// Messages whose text is here and can't be searched yet.
    pub fn unindexed(&self, limit: u32) -> Result<Vec<u64>> {
        self.db
            .prepare_cached("SELECT msgid FROM messages WHERE has_body = 1 AND indexed = 0 LIMIT ?1")?
            .query_map([limit], |row| read_id(row, 0))?
            .collect()
    }

    pub fn index(&mut self, msgid: u64, text: &str, attachments: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        index_body(&tx, msgid, text, attachments)?;
        tx.commit()
    }

    /// The threads with a message that's looked for, newest first.
    pub fn search(&self, query: &Query, limit: u32) -> Result<Vec<crate::Place>> {
        let mut wheres = vec!["m.folder = ?".to_owned()];
        let mut values: Vec<Value> = vec![Value::Integer(match query.folder {
            Folder::AllMail => 0,
            Folder::Spam => 1,
            Folder::Trash => 2,
        })];
        if !query.words.is_empty() {
            wheres.push("m.msgid IN (SELECT rowid FROM search WHERE search MATCH ?)".into());
            values.push(Value::Text(query.words.clone()));
        }
        if let Some(unread) = query.unread {
            wheres.push(format!("m.seen = {}", u8::from(!unread)));
        }
        if query.starred {
            wheres.push("m.starred = 1".into());
        }
        if query.important {
            wheres.push("(m.priority >= 0.7 OR EXISTS (SELECT 1 FROM views v WHERE v.msgid = m.msgid AND v.label = '\\Important'))".into());
        }
        if query.attachment {
            wheres.push("m.has_attachment = 1".into());
        }
        if let Some(bulk) = query.subscriptions {
            wheres.push(format!("m.bulk = {}", u8::from(bulk)));
        }
        for (labels, exists) in [(&query.labels, "EXISTS"), (&query.without, "NOT EXISTS")] {
            for label in labels {
                wheres.push(format!("{exists} (SELECT 1 FROM views v WHERE v.msgid = m.msgid AND v.label = ? COLLATE NOCASE)"));
                values.push(Value::Text(label.clone()));
            }
        }
        for (limit, how) in [(query.before, "m.date < ?"), (query.after, "m.date >= ?")] {
            if let Some(limit) = limit {
                wheres.push(how.into());
                values.push(Value::Integer(limit));
            }
        }
        for (limit, how) in [(query.larger, "m.size > ?"), (query.smaller, "m.size < ?")] {
            if let Some(limit) = limit {
                wheres.push(how.into());
                values.push(Value::Integer(limit.into()));
            }
        }
        values.push(Value::Integer(limit.into()));
        self.db
            .prepare_cached(&format!(
                "SELECT m.thrid, MAX(m.date) FROM messages m WHERE {} GROUP BY m.thrid ORDER BY 2 DESC LIMIT ?",
                wheres.join(" AND ")
            ))?
            .query_map(rusqlite::params_from_iter(values), |row| {
                Ok(crate::Place { thrid: read_id(row, 0)?, date: row.get(1)?, text: String::new() })
            })?
            .collect()
    }
}
