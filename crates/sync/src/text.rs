//! A message as text.

use mail_parser::MessageParser;

/// How much of a message the list shows.
const SNIPPET: usize = 140;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readable {
    pub text: String,
    /// Names and sizes.
    pub attachments: Vec<(String, u32)>,
}

/// The text of a message, made from its HTML if it has no other.
pub fn readable(raw: &[u8]) -> Readable {
    let Some(message) = MessageParser::default().parse(raw) else {
        return Readable::default();
    };
    let texts: Vec<_> = message.text_bodies().collect();
    let attachments = message.attachments().map(|part| {
        let name = part.attachment_name().map(str::trim).filter(|name| !name.is_empty());
        (name.unwrap_or("attachment").to_owned(), u32::try_from(part.decoded_len()).unwrap_or(u32::MAX))
    });
    Readable {
        text: texts.join("\n").replace("\r\n", "\n").trim().to_owned(),
        attachments: attachments.collect(),
    }
}

/// The first of a text, on one line.
pub fn snippet(text: &str) -> String {
    // Newsletters pad what's shown of them with characters that can't be seen.
    let unseen = |letter: &char| matches!(letter, '\u{34f}' | '\u{ad}' | '\u{200b}' | '\u{200c}' | '\u{200e}' | '\u{200f}' | '\u{2060}' | '\u{feff}');
    let mut line = String::new();
    let mut length = 0;
    // Far enough in to get past the padding, without going through a whole newsletter.
    let mut gap = false;
    for letter in text.chars().take(20_000).filter(|letter| !unseen(letter)) {
        if letter.is_whitespace() || letter.is_control() {
            gap = length > 0;
            continue;
        }
        if gap {
            line.push(' ');
            length += 1;
            gap = false;
            if length == SNIPPET {
                break;
            }
        }
        line.push(letter);
        length += 1;
        if length == SNIPPET {
            break;
        }
    }
    line
}
