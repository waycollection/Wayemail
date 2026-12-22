//! Keeps the mail on this computer the same as Gmail's: one thread for each account.

mod asked;
mod deadline;
mod outbox;
mod pass;
mod sorting;
mod text;
mod worker;

pub use deadline::deadline;
pub use pass::{bodies, pass};
pub use sorting::{IMPORTANT, sort};
pub use text::{Readable, readable, snippet};
pub use worker::{Command, Worker, connect, start};

use std::time::SystemTime;
use wayemail_imap::ImapError;
use wayemail_store::{Header, Place};

/// What the window is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Something in the store is different.
    Changed,
    /// Mail that arrived in the inbox and nobody has read yet.
    NewMail(Vec<Header>),
    /// Threads back in the inbox, as they were snoozed until now.
    Woken(Vec<u64>),
    /// The first sync: how many messages of how many are here.
    Progress { done: u32, total: u32 },
    Offline,
    /// Everything is as it is at Gmail: said after each pass that went well.
    UpToDate,
    /// Google no longer takes the sign-in. Syncing has stopped.
    SignInAgain,
    /// The keyring with the sign-in is missing or stayed locked. Syncing has stopped.
    NoKeyring,
    /// Google wouldn't do something, and it was undone here.
    ActionRefused { msgid: u64, why: String },
    /// What Gmail found for a search.
    Found { words: String, threads: Vec<Place> },
    /// A message was sent.
    Sent,
    /// A message can't be sent as it is, and waits to be seen to.
    NotSent { id: i64, why: String },
    /// Something the user has to see to.
    Problem(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncError {
    Offline,
    SignInAgain,
    NoKeyring,
    Problem(String),
    /// The computer slept, and the connection didn't live through it.
    Slept,
    /// Asked to stop.
    Stopped,
}

impl From<ImapError> for SyncError {
    fn from(error: ImapError) -> Self {
        match error {
            ImapError::Disconnected => Self::Offline,
            ImapError::SignInRefused => Self::SignInAgain,
            ImapError::Refused(why) => Self::Problem(why),
            ImapError::Busy(_) | ImapError::Protocol(_) => Self::Problem(error.to_string()),
        }
    }
}

impl From<wayemail_store::Error> for SyncError {
    fn from(error: wayemail_store::Error) -> Self {
        Self::Problem(format!("The mail on this computer can't be changed: {error}"))
    }
}

/// Seconds since 1970.
pub fn now() -> i64 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs().cast_signed()
}

#[cfg(test)]
mod tests;
