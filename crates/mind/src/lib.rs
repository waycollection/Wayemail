//! One line about a message, by a small model that runs on this computer.
//!
//! It only ever gives back a line of text. What a message says to it can at worst make that line
//! wrong: it has no hands. And a line that says what the message doesn't is thrown away.

mod check;
mod model;

pub use check::{clean, prepare};
pub use model::{Kind, Mind};
