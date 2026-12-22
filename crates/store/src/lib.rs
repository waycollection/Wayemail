//! Mail kept on this computer: one SQLite database for each account.
//!
//! What Google last said about a message is kept apart from what's shown, which is that with the
//! actions still waiting to be sent on top. So a star made here never flickers off while an older
//! answer comes in, and an action Google refuses is undone by forgetting it.

mod actions;
mod mailing;
mod messages;
mod search;
mod sorting;

use rusqlite::Connection;
use std::{path::Path, time::Duration};

pub use mailing::{Draft, Outgoing, Person, Stands};
pub use rusqlite::Error;
pub use search::Query;
pub use sorting::{Habit, Habits, Unsorted};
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
    /// Everyone it's to and copied to.
    pub recipients: Vec<Recipient>,
    pub message_id: String,
    /// The ids of what it answers, first to last.
    pub refs: String,
    /// Where answers go, if not to who sent it.
    pub reply_to: String,
    /// Sent to many at once.
    pub bulk: bool,
    /// Where to ask to get no more of it: `List-Unsubscribe`, as it came.
    pub unsubscribe: String,
    /// When it arrived, in seconds since 1970.
    pub date: i64,
    pub size: u32,
    pub seen: bool,
    pub starred: bool,
    /// Gmail's, its own ones as `\Inbox`.
    pub labels: Vec<String>,
    pub has_attachment: bool,
}

/// Someone a message is to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recipient {
    pub name: String,
    pub address: String,
    /// Copied to, rather than to.
    pub copied: bool,
}

/// What's listed of a view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Filter {
    #[default]
    Everything,
    /// Without what's sent to many at once.
    NoSubscriptions,
    OnlySubscriptions,
    Unread,
}

/// A line of the list.
#[derive(Clone, Debug, Default, PartialEq)]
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
    pub bulk: bool,
    /// One line about its newest message, by the model that runs here.
    pub summary: String,
    pub deadline: Option<i64>,
    /// How likely it matters, from 0 to 1, and why.
    pub priority: f32,
    pub reason: String,
}

/// A thread in a list, and what it's sorted by there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub thrid: u64,
    pub date: i64,
    /// The sender or the subject, when sorted by those.
    pub text: String,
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

/// Where Gmail keeps a message: in All Mail, or outside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Folder {
    #[default]
    AllMail,
    Spam,
    Trash,
}

impl Folder {
    pub const ALL: [Self; 3] = [Self::AllMail, Self::Spam, Self::Trash];
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Inbox,
    Starred,
    Snoozed,
    Important,
    Sent,
    Drafts,
    /// In All Mail, and neither in the inbox nor written here.
    Archived,
    AllMail,
    Spam,
    Trash,
    Label(String),
}

impl View {
    pub fn folder(&self) -> Folder {
        match self {
            Self::Spam => Folder::Spam,
            Self::Trash => Folder::Trash,
            _ => Folder::AllMail,
        }
    }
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Archive,
    /// Back in the inbox, from wherever it is.
    Inbox,
    Delete,
    Spam,
    Star(bool),
    Read(bool),
    /// Puts a label on, or takes it off.
    Label(String, bool),
}

/// An action waiting to be sent to Google.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Queued {
    pub id: i64,
    pub msgid: u64,
    pub action: Action,
}

pub struct Store {
    db: Connection,
}

/// How the database came to be, one step for each version. Never change one: add another.
const STEPS: [&str; 3] =
    [include_str!("schema_v1.sql"), include_str!("schema_v2.sql"), include_str!("schema_v3.sql")];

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
        let version = tx.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))? as usize;
        for step in STEPS.iter().skip(version) {
            tx.execute_batch(step)?;
        }
        if version < STEPS.len() {
            tx.pragma_update(None, "user_version", STEPS.len() as u32)?;
        }
        tx.commit()?;
        Ok(store)
    }
}

#[cfg(test)]
mod tests;
