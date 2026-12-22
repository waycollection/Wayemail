//! A message as text.

use mail_parser::{MessageParser, PartKind};

/// How much of a message the list shows.
const SNIPPET: usize = 140;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readable {
    pub text: String,
    /// The message as it was made to look, if it has more than text.
    pub html: Option<String>,
    /// Pictures that came with it, by the id its HTML has for them.
    pub inline: Vec<(String, Vec<u8>)>,
    /// Names and sizes.
    pub attachments: Vec<(String, u32)>,
}

/// The text of a message, made from its HTML if it has no other.
pub fn readable(raw: &[u8]) -> Readable {
    let Some(message) = MessageParser::default().parse(raw) else {
        return Readable::default();
    };
    let texts: Vec<_> = message.text_bodies().collect();
    // What's shown within the text isn't attached to it.
    let shown = |part: &mail_parser::MessagePart<'_>| {
        part.content_id().is_some() && part.content_disposition().is_none_or(|how| how.is_inline())
    };
    let attachments = message.attachments().filter(|part| !shown(part)).map(|part| {
        let name = part.attachment_name().map(str::trim).filter(|name| !name.is_empty());
        (name.unwrap_or("attachment").to_owned(), u32::try_from(part.decoded_len()).unwrap_or(u32::MAX))
    });
    Readable {
        html: html(&message.root()),
        inline: inline(&message.root()),
        text: texts.join("\n").replace("\r\n", "\n").trim().to_owned(),
        attachments: attachments.collect(),
    }
}

fn html(message: &mail_parser::MessageRef<'_>) -> Option<String> {
    let parts: Vec<_> = message.html_body().collect();
    // Without any part of HTML, what's asked for as such is only the text again.
    parts.iter().any(|part| matches!(part.kind(), PartKind::Html)).then(|| message.html_bodies().collect::<Vec<_>>().join("\n"))
}

fn inline(message: &mail_parser::MessageRef<'_>) -> Vec<(String, Vec<u8>)> {
    message
        .parts()
        .filter_map(|part| {
            let id = part.content_id()?.trim_matches(['<', '>', ' ']).to_owned();
            let picture = part.content_type()?.ctype().eq_ignore_ascii_case("image");
            picture.then(|| (id, part.decoded().into_owned()))
        })
        .collect()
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
