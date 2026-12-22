//! Writing mail: who to, what's being written, and what's on its way.

use crate::{
    Result, Store,
    messages::{id, read_id},
};
use rusqlite::{OptionalExtension as _, params};

/// Someone mail came from or went to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub address: String,
}

/// A message being written, as whoever writes it keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub id: i64,
    pub content: String,
    pub updated: i64,
    /// Its copy in Gmail's Drafts: the folder's validity, and its number there.
    pub copy: Option<(u32, u32)>,
}

/// A message to be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outgoing {
    pub id: i64,
    pub raw: Vec<u8>,
    pub sender: String,
    pub recipients: Vec<String>,
    pub due: i64,
    pub content: String,
    /// Why it couldn't be sent, if it was tried.
    pub problem: String,
}

impl Store {
    /// The people whose name or address begins with what's typed, those written to most first.
    pub fn people(&self, typed: &str, limit: u32) -> Result<Vec<Person>> {
        let typed = typed.trim().to_lowercase();
        if typed.is_empty() {
            return Ok(vec![]);
        }
        let safe = typed.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
        self.db
            .prepare_cached(
                "SELECT address, MAX(CASE WHEN name <> '' AND name <> address THEN name ELSE '' END),
                     SUM(sent * (role > 0)) AS written, COUNT(*) AS seen
                 FROM addresses a JOIN messages m ON m.msgid = a.msgid
                 WHERE (address LIKE ?1 ESCAPE '\\' OR name LIKE ?1 ESCAPE '\\' OR name LIKE ?2 ESCAPE '\\')
                     AND (role > 0 OR m.bulk = 0 OR sent)
                     AND address NOT LIKE '%noreply%' AND address NOT LIKE '%no-reply%'
                 GROUP BY address ORDER BY written DESC, seen DESC, address LIMIT ?3",
            )?
            .query_map(params![format!("{safe}%"), format!("% {safe}%"), limit], |row| {
                Ok(Person { address: row.get(0)?, name: row.get(1)? })
            })?
            .collect()
    }

    /// Whether the user ever wrote to this address.
    pub fn wrote_to(&self, address: &str) -> Result<bool> {
        self.db
            .prepare_cached("SELECT 1 FROM addresses WHERE address = ?1 AND sent = 1 AND role > 0")?
            .exists([address])
    }

    /// What the user is called in the mail they sent, most of the time.
    pub fn own_name(&self, address: &str) -> Result<String> {
        self.db
            .prepare_cached("SELECT name FROM addresses WHERE address = ?1 AND role = 0 AND sent = 1 AND name <> '' GROUP BY name ORDER BY COUNT(*) DESC LIMIT 1")?
            .query_row([address], |row| row.get(0))
            .optional()
            .map(Option::unwrap_or_default)
    }

    /// Keeps a draft: a new one, or a newer state of one.
    pub fn put_draft(&mut self, draft: Option<i64>, content: &str, now: i64) -> Result<i64> {
        if let Some(draft) = draft {
            let known = self.db.execute(
                "UPDATE drafts SET content = ?2, updated = ?3, synced = 0 WHERE id = ?1",
                params![draft, content, now],
            )?;
            if known > 0 {
                return Ok(draft);
            }
        }
        self.db.execute("INSERT INTO drafts (content, updated) VALUES (?1, ?2)", params![content, now])?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn drafts(&self) -> Result<Vec<Draft>> {
        self.read_drafts("1 ORDER BY updated DESC")
    }

    /// Those whose copy at Gmail is behind, and that weren't changed since `before`.
    pub fn unsynced_drafts(&self, before: i64) -> Result<Vec<Draft>> {
        self.read_drafts(&format!("synced = 0 AND updated <= {before} ORDER BY updated"))
    }

    fn read_drafts(&self, which: &str) -> Result<Vec<Draft>> {
        self.db
            .prepare_cached(&format!("SELECT id, content, updated, uidvalidity, uid FROM drafts WHERE {which}"))?
            .query_map([], |row| {
                Ok(Draft {
                    id: row.get(0)?,
                    content: row.get(1)?,
                    updated: row.get(2)?,
                    copy: row.get::<_, Option<u32>>(3)?.zip(row.get(4)?),
                })
            })?
            .collect()
    }

    /// A draft's copy is at Gmail now, as it was when it was `updated`.
    pub fn draft_synced(&mut self, draft: i64, updated: i64, copy: Option<(u32, u32)>) -> Result<()> {
        let (validity, uid) = copy.unzip();
        self.db.execute(
            "UPDATE drafts SET uidvalidity = ?2, uid = ?3, synced = (updated = ?4) WHERE id = ?1",
            params![draft, validity, uid, updated],
        )?;
        Ok(())
    }

    /// Forgets a draft. Gives where its copy is, to be taken away as well.
    pub fn remove_draft(&mut self, draft: i64) -> Result<Option<(u32, u32)>> {
        let copy = self
            .db
            .query_row("DELETE FROM drafts WHERE id = ?1 RETURNING uidvalidity, uid", [draft], |row| {
                Ok(row.get::<_, Option<u32>>(0)?.zip(row.get(1)?))
            })
            .optional()?;
        Ok(copy.flatten())
    }

    /// Has a message sent from `due` on.
    pub fn send(&mut self, raw: &[u8], sender: &str, recipients: &[String], due: i64, content: &str) -> Result<i64> {
        let recipients = serde_json::to_string(recipients).unwrap_or_default();
        self.db.execute(
            "INSERT INTO outbox (raw, sender, recipients, due, content) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![raw, sender, recipients, due, content],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// What's to be sent by now.
    pub fn outgoing(&self, now: i64) -> Result<Vec<Outgoing>> {
        self.db
            .prepare_cached("SELECT id, raw, sender, recipients, due, content, problem FROM outbox WHERE due <= ?1 ORDER BY due, id")?
            .query_map([now], |row| {
                Ok(Outgoing {
                    id: row.get(0)?,
                    raw: row.get(1)?,
                    sender: row.get(2)?,
                    recipients: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
                    due: row.get(4)?,
                    content: row.get(5)?,
                    problem: row.get(6)?,
                })
            })?
            .collect()
    }

    /// When the next message is to be sent.
    pub fn next_outgoing(&self, now: i64) -> Result<Option<i64>> {
        self.db.query_row("SELECT MIN(due) FROM outbox WHERE due > ?1", [now], |row| row.get(0))
    }

    /// It's sent, or called back: takes it out. Gives what it was written as, if it was still there.
    pub fn take_outgoing(&mut self, message: i64) -> Result<Option<String>> {
        self.db.query_row("DELETE FROM outbox WHERE id = ?1 RETURNING content", [message], |row| row.get(0)).optional()
    }

    /// It couldn't be sent: why, and when it's tried again.
    pub fn delay_outgoing(&mut self, message: i64, problem: &str, due: i64) -> Result<()> {
        self.db.execute("UPDATE outbox SET problem = ?2, due = ?3 WHERE id = ?1", params![message, problem, due])?;
        Ok(())
    }

    /// The message with this `Message-ID`, if it's here.
    pub fn by_message_id(&self, message_id: &str) -> Result<Option<u64>> {
        self.db
            .prepare("SELECT msgid FROM messages WHERE message_id = ?1 LIMIT 1")?
            .query_row([message_id], |row| read_id(row, 0))
            .optional()
    }

    /// The thread a message is in.
    pub fn thread_of(&self, msgid: u64) -> Result<Option<u64>> {
        self.db
            .prepare_cached("SELECT thrid FROM messages WHERE msgid = ?1")?
            .query_row([id(msgid)], |row| read_id(row, 0))
            .optional()
    }
}
