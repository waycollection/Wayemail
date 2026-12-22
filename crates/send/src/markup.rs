//! What's typed, as simple HTML: `**bold**`, `_italic_`, `~~struck~~`, `[words](address)`, lines
//! that begin with `- `, `1. ` or `> `. Everything else is as it was typed.

use crate::message::escape;

/// What a line is part of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Block {
    None,
    Bullets,
    Numbers,
    Quote,
}

impl Block {
    fn tags(self) -> (&'static str, &'static str) {
        match self {
            Self::None => ("", ""),
            Self::Bullets => ("<ul>", "</ul>"),
            Self::Numbers => ("<ol>", "</ol>"),
            Self::Quote => ("<blockquote style=\"margin:0 0 0 .8ex;border-left:2px solid #ccc;padding-left:1ex\">", "</blockquote>"),
        }
    }
}

pub fn to_html(text: &str) -> String {
    let mut html = String::with_capacity(text.len() + text.len() / 4);
    let mut open = Block::None;
    for line in text.replace("\r\n", "\n").split('\n') {
        let numbered = line.split_once(". ").filter(|(number, _)| !number.is_empty() && number.len() < 4 && number.bytes().all(|byte| byte.is_ascii_digit()));
        let (block, rest) = if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            (Block::Bullets, rest)
        } else if let Some((_, rest)) = numbered {
            (Block::Numbers, rest)
        } else if let Some(rest) = line.strip_prefix('>') {
            (Block::Quote, rest.strip_prefix(' ').unwrap_or(rest))
        } else {
            (Block::None, line)
        };
        if block != open {
            html.push_str(open.tags().1);
            html.push_str(block.tags().0);
            open = block;
        }
        match block {
            Block::Bullets | Block::Numbers => {
                html.push_str("<li dir=\"auto\">");
                html.push_str(&line_html(rest));
                html.push_str("</li>");
            }
            Block::None | Block::Quote => {
                // A block of its own, so that Arabic and English lines each go their own way.
                html.push_str("<div dir=\"auto\">");
                html.push_str(&if rest.trim().is_empty() { "<br>".into() } else { line_html(rest) });
                html.push_str("</div>");
            }
        }
    }
    html.push_str(open.tags().1);
    html
}

/// One line's own marks.
fn line_html(line: &str) -> String {
    let mut html = String::new();
    let mut rest = line;
    let mut before: Option<char> = None;
    'next: while let Some(letter) = rest.chars().next() {
        // `[words](address)`
        if letter == '['
            && let Some((words, after)) = rest[1..].split_once("](")
            && let Some((address, after)) = after.split_once(')')
            && !words.is_empty()
            && !words.contains('[')
            && let Some(address) = safe(address)
        {
            html.push_str(&format!("<a href=\"{}\">{}</a>", escape(&address), line_html(words)));
            (rest, before) = (after, Some(')'));
            continue;
        }
        if rest.starts_with("https://") || rest.starts_with("http://") {
            let end = rest.find(|letter: char| letter.is_whitespace() || matches!(letter, '<' | '>' | '"')).unwrap_or(rest.len());
            let address = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'']);
            if address.len() > 8 {
                html.push_str(&format!("<a href=\"{0}\">{0}</a>", escape(address)));
                (rest, before) = (&rest[address.len()..], Some('/'));
                continue;
            }
        }
        for (mark, tag) in [("**", "b"), ("~~", "s"), ("__", "u"), ("*", "i"), ("_", "i")] {
            // Marks stand at a word's edges: `snake_case` and `2 * 3 * 4` have none.
            let opens = rest.starts_with(mark) && !before.is_some_and(char::is_alphanumeric);
            if !opens {
                continue;
            }
            let inner = &rest[mark.len()..];
            let ends = inner.match_indices(mark).map(|(at, _)| at).find(|at| {
                let next = inner[at + mark.len()..].chars().next();
                *at > 0
                    && !inner[..*at].ends_with(char::is_whitespace)
                    && !next.is_some_and(|next| next.is_alphanumeric() || mark.starts_with(next))
            });
            if let Some(end) = ends.filter(|_| !inner.starts_with(char::is_whitespace)) {
                html.push_str(&format!("<{tag}>{}</{tag}>", line_html(&inner[..end])));
                rest = &inner[end + mark.len()..];
                before = mark.chars().next();
                continue 'next;
            }
        }
        html.push_str(&escape(letter.encode_utf8(&mut [0; 4])));
        rest = &rest[letter.len_utf8()..];
        before = Some(letter);
    }
    html
}

/// An address that may be linked to, with `https://` where it has none.
fn safe(address: &str) -> Option<String> {
    let address = address.trim();
    if address.is_empty() || address.contains(char::is_whitespace) {
        return None;
    }
    match address.split_once(':') {
        Some((scheme, _)) if matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https" | "mailto" | "tel") => Some(address.into()),
        Some((scheme, _)) if scheme.chars().all(|letter| letter.is_ascii_alphanumeric()) && !scheme.contains('.') => None,
        _ => Some(format!("https://{address}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> String {
        to_html(text).replace("<div dir=\"auto\">", "").replace("</div>", "|")
    }

    #[test]
    fn marks_become_looks() {
        assert_eq!(line("a **b _c_** ~~d~~ __e__ *f*."), "a <b>b <i>c</i></b> <s>d</s> <u>e</u> <i>f</i>.|");
        assert_eq!(line("[the *plan*](example.com/a_b) https://x.org/a_b_c?d=e&f."), "<a href=\"https://example.com/a_b\">the <i>plan</i></a> <a href=\"https://x.org/a_b_c?d=e&amp;f\">https://x.org/a_b_c?d=e&amp;f</a>.|");
    }

    #[test]
    fn what_isnt_a_mark_stays() {
        for plain in ["snake_case_name", "2 * 3 * 4", "**", "a ** b", "*open", "5 _ 6", "[a](javascript:x)", "[a]", "f(x)[1](2 3)"] {
            assert_eq!(line(plain), format!("{plain}|"), "{plain}");
        }
        assert_eq!(line("<script>\"&"), "&lt;script&gt;&quot;&amp;|");
    }

    #[test]
    fn lines_and_lists() {
        assert_eq!(line("a\n\nb"), "a|<br>|b|");
        assert_eq!(
            to_html("- one\n- two\n1. x\nend").replace(" dir=\"auto\"", ""),
            "<ul><li>one</li><li>two</li></ul><ol><li>x</li></ol><div>end</div>"
        );
        assert!(to_html("> said\nmine").contains("<div dir=\"auto\">said</div></blockquote><div dir=\"auto\">mine</div>"));
    }
}
