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
    pub message_id: String,
    pub stands: Stands,
    /// When it was handed over last.
    pub tried: i64,
}

/// How far a message is on its way out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// For its time, or to be tried again.
    Waits,
    /// Handed over. If nothing is being sent, it isn't known whether that went well.
    HandedOver,
    /// For the user to see to.
    Stuck,
}

const OUTGOING: &str = "id, raw, sender, recipients, due, content, problem, message_id, state, tried";

fn read_outgoing(row: &rusqlite::Row<'_>) -> Result<Outgoing> {
    Ok(Outgoing {
        id: row.get(0)?,
        raw: row.get(1)?,
        sender: row.get(2)?,
        recipients: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
        due: row.get(4)?,
        content: row.get(5)?,
        problem: row.get(6)?,
        message_id: row.get(7)?,
        stands: match row.get(8)? {
            0 => Stands::Waits,
            1 => Stands::HandedOver,
            _ => Stands::Stuck,
        },
        tried: row.get(9)?,
    })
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

    /// A draft's copy is at Gmail now, as it was when it was `updated`. If the draft is gone by
    /// now, so is its copy to be.
    pub fn draft_synced(&mut self, draft: i64, updated: i64, copy: Option<(u32, u32)>) -> Result<()> {
        let (validity, uid) = copy.unzip();
        let known = self.db.execute(
            "UPDATE drafts SET uidvalidity = ?2, uid = ?3, synced = (updated = ?4) WHERE id = ?1",
            params![draft, validity, uid, updated],
        )?;
        if known == 0 && copy.is_some() {
            self.db.execute("INSERT OR IGNORE INTO stale_copies VALUES (?1, ?2)", params![validity, uid])?;
        }
        Ok(())
    }

    /// Forgets a draft. Its copy at Gmail is to be taken away as well.
    pub fn remove_draft(&mut self, draft: i64) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO stale_copies SELECT uidvalidity, uid FROM drafts WHERE id = ?1 AND uid IS NOT NULL AND uidvalidity IS NOT NULL",
            [draft],
        )?;
        tx.execute("DELETE FROM drafts WHERE id = ?1", [draft])?;
        tx.commit()
    }

    /// Copies of drafts to be taken away at Gmail.
    pub fn stale_copies(&self) -> Result<Vec<(u32, u32)>> {
        self.db.prepare_cached("SELECT uidvalidity, uid FROM stale_copies")?.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
    }

    pub fn forget_copy(&mut self, (validity, uid): (u32, u32)) -> Result<()> {
        self.db.execute("DELETE FROM stale_copies WHERE uidvalidity = ?1 AND uid = ?2", [validity, uid])?;
        Ok(())
    }

    /// Has a message sent from `due` on.
    pub fn send(&mut self, raw: &[u8], sender: &str, recipients: &[String], due: i64, content: &str, message_id: &str) -> Result<i64> {
        let recipients = serde_json::to_string(recipients).unwrap_or_default();
        self.db.execute(
            "INSERT INTO outbox (raw, sender, recipients, due, content, message_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![raw, sender, recipients, due, content, message_id],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// All that's on its way out, the next first. Without what's sent, which may be long.
    pub fn outbox(&self) -> Result<Vec<Outgoing>> {
        self.db.prepare_cached(&format!("SELECT {} FROM outbox ORDER BY due, id", OUTGOING.replacen("raw", "x''", 1)))?.query_map([], read_outgoing)?.collect()
    }

    /// The next message that's due, handed over with this: from now on it can't be called back,
    /// and isn't given again, even if this is the last thing done.
    pub fn hand_over(&mut self, now: i64) -> Result<Option<Outgoing>> {
        self.db
            .prepare_cached(&format!(
                "UPDATE outbox SET state = 1, tried = ?1, due = ?1 WHERE id = (SELECT id FROM outbox WHERE state = 0 AND due <= ?1 ORDER BY due, id LIMIT 1) RETURNING {OUTGOING}"
            ))?
            .query_row([now], read_outgoing)
            .optional()
    }

    /// When there's something to do about a message next.
    pub fn next_outgoing(&self, now: i64) -> Result<Option<i64>> {
        self.db.query_row("SELECT MIN(due) FROM outbox WHERE due > ?1 AND state < 2", [now], |row| row.get(0))
    }

    /// It's sent.
    pub fn sent(&mut self, message: i64) -> Result<()> {
        self.db.execute("DELETE FROM outbox WHERE id = ?1", [message])?;
        Ok(())
    }

    /// Takes a message back, as a draft: what it was written as, and the draft's number. Nothing
    /// if it was handed over already.
    pub fn call_back(&mut self, message: i64, now: i64) -> Result<Option<(String, i64)>> {
        let tx = self.db.transaction()?;
        let content: Option<String> =
            tx.query_row("DELETE FROM outbox WHERE id = ?1 AND state <> 1 RETURNING content", [message], |row| row.get(0)).optional()?;
        let Some(content) = content else {
            return Ok(None);
        };
        tx.execute("INSERT INTO drafts (content, updated) VALUES (?1, ?2)", params![content, now])?;
        let draft = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Some((content, draft)))
    }

    /// It surely wasn't sent: why, and when it's tried again.
    pub fn delay_outgoing(&mut self, message: i64, problem: &str, due: i64) -> Result<()> {
        self.db.execute("UPDATE outbox SET state = 0, problem = ?2, due = ?3 WHERE id = ?1", params![message, problem, due])?;
        Ok(())
    }

    /// It isn't known whether it was sent: looked for again at `due`.
    pub fn look_again(&mut self, message: i64, due: i64) -> Result<()> {
        self.db.execute("UPDATE outbox SET due = ?2 WHERE id = ?1 AND state = 1", params![message, due])?;
        Ok(())
    }

    /// It isn't tried again unless the user says so.
    pub fn stick(&mut self, message: i64, problem: &str) -> Result<()> {
        self.db.execute("UPDATE outbox SET state = 2, problem = ?2 WHERE id = ?1", params![message, problem])?;
        Ok(())
    }

    /// The user says to send it now.
    pub fn send_now(&mut self, message: i64, now: i64) -> Result<()> {
        self.db.execute("UPDATE outbox SET state = 0, problem = '', due = ?2 WHERE id = ?1 AND state <> 1", params![message, now])?;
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
