//! A small IMAP client for Gmail: only what Wayemail asks for, with Gmail's own message ids,
//! threads and labels.

mod client;
mod gmail;
mod parse;

pub use client::{Client, TlsStream, connect, secure, slept};

use std::fmt;
use wayemail_store::{Action, Folder, Header};

/// A folder, as it was when it was opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selected {
    pub uidvalidity: u32,
    pub uidnext: u32,
    pub exists: u32,
    pub modseq: u64,
}

/// What a message's flags and labels are now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub uid: u32,
    pub seen: bool,
    pub starred: bool,
    pub labels: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImapError {
    Disconnected,
    SignInRefused,
    /// Google said not now, and why.
    Busy(String),
    /// Google said no, and why.
    Refused(String),
    /// Something that isn't IMAP as we know it.
    Protocol(String),
}

impl fmt::Display for ImapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disconnected => f.write_str("The connection to Gmail was lost"),
            Self::SignInRefused => f.write_str("Gmail didn't take the sign-in"),
            Self::Busy(why) => write!(f, "Gmail is busy: {why}"),
            Self::Refused(why) => write!(f, "Gmail refused: {why}"),
            Self::Protocol(what) => write!(f, "Gmail's answer wasn't understood: {what}"),
        }
    }
}

impl std::error::Error for ImapError {}

pub type Result<T> = std::result::Result<T, ImapError>;

/// An account's mail at Google.
pub trait Mailbox {
    /// Opens a folder, for its numbers as they are now. Nothing if it's hidden from IMAP in
    /// Gmail's settings.
    fn open(&mut self, folder: Folder) -> Result<Option<Selected>>;
    /// Messages numbered from `from` to `to`, both included.
    fn headers(&mut self, folder: Folder, from: u32, to: u32) -> Result<Vec<Header>>;
    /// The whole message, without marking it read. Nothing if it's gone.
    fn body(&mut self, folder: Folder, uid: u32) -> Result<Option<Vec<u8>>>;
    fn changed_since(&mut self, folder: Folder, modseq: u64) -> Result<Vec<Changed>>;
    fn all_uids(&mut self, folder: Folder) -> Result<Vec<u32>>;
    /// Does the same to any number of messages.
    fn apply(&mut self, folder: Folder, uids: &[u32], action: &Action) -> Result<()>;
    /// Puts a draft in Gmail's Drafts, in place of its copy there before.
    fn put_draft(&mut self, raw: &[u8], before: Option<(u32, u32)>) -> Result<Option<(u32, u32)>>;
    /// The messages in a folder that Gmail finds for a search, written as in Gmail.
    fn search(&mut self, folder: Folder, words: &str) -> Result<Vec<u32>>;
    /// Takes a draft's copy away.
    fn remove_draft(&mut self, copy: (u32, u32)) -> Result<()>;
}

#[cfg(test)]
mod tests;
