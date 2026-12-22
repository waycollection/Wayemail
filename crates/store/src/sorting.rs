//! What tells whether a message matters: what the user does with its sender's mail, and what's worked
//! out from that.

use crate::{
    Result, Store,
    messages::{id, read_id},
};
use rusqlite::{OptionalExtension as _, params};

/// What the user did so far with a sender's mail.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Habits {
    pub opened: u32,
    pub starred: u32,
    pub replied: u32,
    pub archived_unread: u32,
    pub deleted: u32,
    /// How often the user wrote to them, and they wrote.
    pub written: u32,
    pub received: u32,
}

/// A message nothing's worked out about yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unsorted {
    pub msgid: u64,
    pub from_name: String,
    pub from_address: String,
    pub subject: String,
    pub to_me: bool,
    pub bulk: bool,
    /// Gmail thinks it's important.
    pub important: bool,
    pub starred: bool,
    /// The user wrote in its thread.
    pub answered: bool,
}

/// Which of the counts goes up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Habit {
    Opened,
    Starred,
    Replied,
    ArchivedUnread,
    Deleted,
}

impl Store {
    pub fn habit(&mut self, address: &str, habit: Habit) -> Result<()> {
        let column = match habit {
            Habit::Opened => "opened",
            Habit::Starred => "starred",
            Habit::Replied => "replied",
            Habit::ArchivedUnread => "archived_unread",
            Habit::Deleted => "deleted",
        };
        self.db
            .prepare_cached(&format!(
                "INSERT INTO habits (address, {column}) VALUES (?1, 1) ON CONFLICT (address) DO UPDATE SET {column} = {column} + 1"
            ))?
            .execute([address])?;
        // What's still unread from them is looked at again.
        self.db
            .prepare_cached("UPDATE messages SET priority = NULL WHERE seen = 0 AND from_address = ?1 COLLATE NOCASE")?
            .execute([address])?;
        Ok(())
    }

    pub fn habits(&self, address: &str) -> Result<Habits> {
        let mut habits = self
            .db
            .prepare_cached("SELECT opened, starred, replied, archived_unread, deleted FROM habits WHERE address = ?1")?
            .query_row([address], |row| {
                Ok(Habits {
                    opened: row.get(0)?,
                    starred: row.get(1)?,
                    replied: row.get(2)?,
                    archived_unread: row.get(3)?,
                    deleted: row.get(4)?,
                    ..Default::default()
                })
            })
            .optional()?
            .unwrap_or_default();
        (habits.written, habits.received) = self
            .db
            .prepare_cached("SELECT IFNULL(SUM(sent AND role > 0), 0), IFNULL(SUM(role = 0 AND NOT sent), 0) FROM addresses WHERE address = ?1")?
            .query_row([address], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(habits)
    }

    /// Mail whose importance isn't worked out, newest first.
    pub fn unsorted(&self, me: &str, limit: u32) -> Result<Vec<Unsorted>> {
        let has = |label: &str| format!("EXISTS (SELECT 1 FROM views v WHERE v.msgid = m.msgid AND v.label = '{label}')");
        self.db
            .prepare_cached(&format!(
                "SELECT msgid, from_name, from_address, subject,
                     EXISTS (SELECT 1 FROM addresses a WHERE a.msgid = m.msgid AND a.role = 1 AND a.address = ?1),
                     bulk, {}, starred,
                     EXISTS (SELECT 1 FROM messages o JOIN views v ON v.msgid = o.msgid AND v.label = '\\Sent' WHERE o.thrid = m.thrid)
                 FROM messages m WHERE priority IS NULL AND folder = 0 ORDER BY date DESC LIMIT ?2",
                has("\\Important")
            ))?
            .query_map(params![me, limit], |row| {
                Ok(Unsorted {
                    msgid: read_id(row, 0)?,
                    from_name: row.get(1)?,
                    from_address: row.get(2)?,
                    subject: row.get(3)?,
                    to_me: row.get(4)?,
                    bulk: row.get(5)?,
                    important: row.get(6)?,
                    starred: row.get(7)?,
                    answered: row.get(8)?,
                })
            })?
            .collect()
    }

    /// The threads of a view with something unread in them that matters, from `since` on.
    pub fn top(&self, view: &crate::View, since: i64) -> Result<Vec<u64>> {
        self.db
            .prepare_cached(
                "SELECT DISTINCT v.thrid FROM messages m JOIN views v ON v.msgid = m.msgid AND v.label = ?1
                 WHERE m.seen = 0 AND m.priority >= 0.7 AND m.date >= ?2",
            )?
            .query_map(params![view.label(), since], |row| read_id(row, 0))?
            .collect()
    }

    pub fn set_priorities(&mut self, found: &[(u64, f32, String)]) -> Result<()> {
        let tx = self.db.transaction()?;
        for (msgid, priority, reason) in found {
            tx.prepare_cached("UPDATE messages SET priority = ?2, reason = ?3 WHERE msgid = ?1")?
                .execute(params![id(*msgid), priority, reason])?;
        }
        tx.commit()
    }

    /// Mail from `since` on that has its text here and no summary yet, newest first.
    pub fn unsummarized(&self, since: i64, limit: u32) -> Result<Vec<u64>> {
        self.db
            .prepare_cached(
                "SELECT m.msgid FROM messages m JOIN views v ON v.msgid = m.msgid AND v.label = '\\Inbox'
                 WHERE summarized = 0 AND has_body = 1 AND m.date >= ?1 ORDER BY m.date DESC LIMIT ?2",
            )?
            .query_map([since, limit.into()], |row| read_id(row, 0))?
            .collect()
    }

    pub fn set_summary(&mut self, msgid: u64, summary: Option<&str>) -> Result<()> {
        self.db.execute(
            "UPDATE messages SET summary = ?2, summarized = ?3 WHERE msgid = ?1",
            params![id(msgid), summary.unwrap_or_default(), if summary.is_some() { 1 } else { 2 }],
        )?;
        Ok(())
    }

    /// By when something's wanted, if a message says so.
    pub fn set_deadline(&mut self, msgid: u64, deadline: Option<i64>) -> Result<()> {
        self.db.execute("UPDATE messages SET deadline = ?2 WHERE msgid = ?1", params![id(msgid), deadline])?;
        Ok(())
    }

    /// Forgets every summary, for another model to make them.
    pub fn forget_summaries(&mut self) -> Result<()> {
        self.db.execute("UPDATE messages SET summary = '', summarized = 0", [])?;
        Ok(())
    }

    /// A message's date, and whether it was sent to many.
    pub fn sent_at(&self, msgid: u64) -> Result<Option<(i64, bool)>> {
        self.db
            .prepare_cached("SELECT date, bulk FROM messages WHERE msgid = ?1")?
            .query_row([id(msgid)], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
    }

    /// A message's sender, subject and date.
    pub fn about(&self, msgid: u64) -> Result<Option<(String, String, i64)>> {
        self.db
            .prepare_cached("SELECT CASE from_name WHEN '' THEN from_address ELSE from_name END, subject, date FROM messages WHERE msgid = ?1")?
            .query_row([id(msgid)], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()
    }
}
