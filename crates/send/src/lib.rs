//! Puts messages together, and gives them to Gmail to send.

mod message;
mod smtp;

pub use message::{Attached, Composed, Person, escape, read_people, reply_subject};
pub use smtp::{SendError, Smtp, connect};

#[cfg(test)]
mod tests;
