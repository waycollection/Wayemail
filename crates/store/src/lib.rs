//! Mail kept on this computer: one SQLite database for each account.
//!
//! What Google last said about a message is kept apart from what's shown, which is that with the
//! actions still waiting to be sent on top. So a star made here never flickers off while an older
//! answer comes in, and an action Google refuses is undone by forgetting it.

mod actions;
mod messages;

use rusqlite::Connection;
use std::{path::Path, time::Duration};

pub use rusqlite::Error;
pub type Result<T> = std::result::Result<T, Error>;

/// A message, without its body.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub msgid: u64,
    pub thrid: u64,
    pub uid: u32,
    pub subject: String,
    pub from_name: String,
    pub from_address: String,
    pub to: String,
    /// When it arrived, in seconds since 1970.
    pub date: i64,
    pub size: u32,
    pub seen: bool,
    pub starred: bool,
    /// Gmail's, its own ones as `\Inbox`.
    pub labels: Vec<String>,
    pub has_attachment: bool,
}

/// A line of the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThreadRow {
    pub thrid: u64,
    pub subject: String,
    pub senders: String,
    pub snippet: String,
    pub date: i64,
    pub unread: u32,
    pub count: u32,
    pub starred: bool,
    pub has_attachment: bool,
}

/// How far syncing has come.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncState {
    pub uidvalidity: u32,
    pub modseq: u64,
    pub highest_uid: u32,
    /// The first sync goes from new to old: the lowest UID it reached. Nothing once it's done.
    pub backfilled_to: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Inbox,
    Starred,
    Important,
    Sent,
    Drafts,
    AllMail,
    Label(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Column {
    From,
    Subject,
    #[default]
    Date,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub by: Column,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Self { by: Column::Date, descending: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Archive,
    Delete,
    Star(bool),
    Read(bool),
}

/// An action waiting to be sent to Google.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Queued {
    pub id: i64,
    pub msgid: u64,
    pub action: Action,
}

pub struct Store {
    db: Connection,
}

const VERSION: i32 = 1;

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let mut db = Connection::open(path)?;
        // One that reads first and writes later is turned away if the other connection wrote in
        // between; asking to write at once has it wait its turn instead.
        db.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        let mut store = Self { db };
        let tx = store.db.transaction()?;
        let version: i32 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            tx.execute_batch(include_str!("schema.sql"))?;
            tx.pragma_update(None, "user_version", VERSION)?;
        }
        tx.commit()?;
        Ok(store)
    }
}

#[cfg(test)]
mod tests;
