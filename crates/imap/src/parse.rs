//! IMAP's answers as values. Tolerant: an odd answer about one message must not stop the rest.

/// Deeper than any real message's structure.
const DEEPEST: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// A word, such as a flag, a number or `NIL`.
    Atom(Vec<u8>),
    /// Quoted text, or a literal.
    Text(Vec<u8>),
    List(Vec<Value>),
}

impl Value {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Atom(bytes) | Self::Text(bytes) => bytes,
            Self::List(_) => &[],
        }
    }

    pub fn list(&self) -> &[Self] {
        match self {
            Self::List(values) => values,
            _ => &[],
        }
    }

    pub fn is(&self, word: &str) -> bool {
        self.bytes().eq_ignore_ascii_case(word.as_bytes())
    }

    pub fn number<T: std::str::FromStr>(&self) -> Option<T> {
        std::str::from_utf8(self.bytes()).ok()?.parse().ok()
    }
}

/// The values on a line, its literals included. What can't be read is skipped.
pub fn values(line: &[u8]) -> Vec<Value> {
    let mut lists = vec![Vec::new()];
    let mut rest = line;
    while let [first, after @ ..] = rest {
        rest = after;
        let value = match first {
            b' ' | b'\r' | b'\n' => continue,
            b'(' => {
                if lists.len() > DEEPEST {
                    break;
                }
                lists.push(Vec::new());
                continue;
            }
            b')' => {
                if lists.len() < 2 {
                    continue;
                }
                Value::List(lists.pop().unwrap_or_default())
            }
            b'"' => {
                let mut text = Vec::new();
                loop {
                    match rest {
                        [b'\\', escaped, after @ ..] => {
                            text.push(*escaped);
                            rest = after;
                        }
                        [b'"', after @ ..] => {
                            rest = after;
                            break;
                        }
                        [byte, after @ ..] => {
                            text.push(*byte);
                            rest = after;
                        }
                        [] => break,
                    }
                }
                Value::Text(text)
            }
            b'{' if literal(&line[..end_of_line(line, line.len() - rest.len())]).is_some() => {
                let end = end_of_line(line, line.len() - rest.len());
                let length = literal(&line[..end]).unwrap_or_default();
                let from = (end + 2).min(line.len());
                let to = from.saturating_add(length).min(line.len());
                rest = &line[to..];
                Value::Text(line[from..to].to_vec())
            }
            _ => {
                // `BODY[HEADER.FIELDS (FROM TO)]` is one word.
                let from = line.len() - rest.len() - 1;
                let mut within = 0_usize;
                let length = line[from..]
                    .iter()
                    .position(|byte| {
                        match byte {
                            b'[' => within += 1,
                            b']' => within = within.saturating_sub(1),
                            b' ' | b'(' | b')' | b'"' => return within == 0,
                            b'\r' | b'\n' => return true,
                            _ => {}
                        }
                        false
                    })
                    .unwrap_or(line.len() - from)
                    .max(1);
                rest = &line[from + length..];
                Value::Atom(line[from..from + length].to_vec())
            }
        };
        if let Some(list) = lists.last_mut() {
            list.push(value);
        }
    }
    // Lists never closed end where the line does.
    while lists.len() > 1 {
        let list = lists.pop().unwrap_or_default();
        if let Some(outer) = lists.last_mut() {
            outer.push(Value::List(list));
        }
    }
    lists.pop().unwrap_or_default()
}

fn end_of_line(line: &[u8], from: usize) -> usize {
    line[from..].windows(2).position(|two| two == b"\r\n").map_or(line.len(), |at| from + at)
}

/// How long the literal is that a line (without its end) announces, as `...{123}`.
pub fn literal(line: &[u8]) -> Option<usize> {
    let line = line.strip_suffix(b"}")?;
    let from = line.iter().rposition(|byte| *byte == b'{')?;
    std::str::from_utf8(&line[from + 1..]).ok()?.parse().ok()
}
