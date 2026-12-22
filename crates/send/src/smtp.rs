//! Sending, over SMTP: only what Gmail needs of it.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    fmt,
    io::{BufRead as _, BufReader, Read, Write},
};
use wayemail_auth::AccessToken;
use wayemail_imap::TlsStream;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendError {
    /// It may work later, as it is.
    Later(String),
    /// It won't, as it is.
    Never(String),
    /// All of it was handed over, and no answer came: it may be sent, or not.
    Unclear,
    SignInRefused,
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Later(why) | Self::Never(why) => f.write_str(why),
            Self::Unclear => f.write_str("The connection was lost while it was being sent"),
            Self::SignInRefused => f.write_str("Gmail didn't take the sign-in"),
        }
    }
}

impl std::error::Error for SendError {}

type Result<T> = std::result::Result<T, SendError>;

pub struct Smtp<S: Read + Write> {
    stream: BufReader<S>,
}

pub fn connect() -> Result<Smtp<TlsStream>> {
    let stream = wayemail_imap::secure("smtp.gmail.com", 465).map_err(|error| SendError::Later(error.to_string()))?;
    Smtp::new(stream)
}

fn lost(_: std::io::Error) -> SendError {
    SendError::Later("The connection to Gmail was lost".into())
}

impl<S: Read + Write> Smtp<S> {
    /// Speaks SMTP over a stream, once the server has greeted.
    pub fn new(stream: S) -> Result<Self> {
        let mut smtp = Self { stream: BufReader::new(stream) };
        smtp.answer()?;
        // Not which computer this is: that's nobody's business.
        smtp.command("EHLO [127.0.0.1]")?;
        Ok(smtp)
    }

    pub fn authenticate(&mut self, address: &str, token: &AccessToken) -> Result<()> {
        let who = STANDARD.encode(format!("user={address}\x01auth=Bearer {}\x01\x01", token.secret()));
        let (code, _) = self.exchange(&format!("AUTH XOAUTH2 {who}"))?;
        match code {
            235 => Ok(()),
            // Why it's refused comes first, and an empty line has it say that it is.
            334 => match self.command("") {
                Err(SendError::Later(why)) => Err(SendError::Later(why)),
                _ => Err(SendError::SignInRefused),
            },
            400..500 => Err(SendError::Later("Gmail is busy".into())),
            _ => Err(SendError::SignInRefused),
        }
    }

    pub fn send(&mut self, sender: &str, recipients: &[String], raw: &[u8]) -> Result<()> {
        for address in recipients.iter().map(String::as_str).chain([sender]) {
            if address.is_empty() || address.contains(|letter: char| letter.is_control() || matches!(letter, '<' | '>' | ' ')) {
                return Err(SendError::Never(format!("“{address}” isn't an email address")));
            }
        }
        if recipients.is_empty() {
            return Err(SendError::Never("It isn't to anyone".into()));
        }
        self.command(&format!("MAIL FROM:<{sender}>"))?;
        for recipient in recipients {
            // To all of them or to none: half sent, nobody could tell to whom.
            if let Err(error) = self.command(&format!("RCPT TO:<{recipient}>")) {
                self.exchange("RSET").ok();
                return Err(match error {
                    SendError::Never(why) => SendError::Never(format!("{recipient}: {why}")),
                    error => error,
                });
            }
        }
        let (code, text) = self.exchange("DATA")?;
        if code != 354 {
            return Err(problem(code, text));
        }
        let stream = self.stream.get_mut();
        // From here on, failing says nothing about whether Gmail has it.
        stream.write_all(&stuffed(raw)).map_err(|_| SendError::Unclear)?;
        stream.flush().map_err(|_| SendError::Unclear)?;
        let (code, text) = self.answer().map_err(|_| SendError::Unclear)?;
        if (200..300).contains(&code) { Ok(()) } else { Err(problem(code, text)) }
    }

    pub fn quit(mut self) {
        self.exchange("QUIT").ok();
    }

    /// Sends a line, and fails unless it's answered well.
    fn command(&mut self, line: &str) -> Result<()> {
        let (code, text) = self.exchange(line)?;
        if (200..300).contains(&code) { Ok(()) } else { Err(problem(code, text)) }
    }

    fn exchange(&mut self, line: &str) -> Result<(u16, String)> {
        let stream = self.stream.get_mut();
        stream.write_all(format!("{line}\r\n").as_bytes()).map_err(lost)?;
        stream.flush().map_err(lost)?;
        self.answer()
    }

    /// An answer: its code, and what it says, over all of its lines.
    fn answer(&mut self) -> Result<(u16, String)> {
        let mut whole = String::new();
        // Longer than any answer there is.
        for _ in 0..200 {
            let mut line = Vec::new();
            self.stream.by_ref().take(4096).read_until(b'\n', &mut line).map_err(lost)?;
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end();
            let code = line.get(..3).and_then(|code| code.parse::<u16>().ok()).ok_or_else(|| SendError::Later("The connection to Gmail was lost".into()))?;
            let text = line.get(4..).unwrap_or_default();
            if !whole.is_empty() {
                whole.push(' ');
            }
            whole.push_str(text);
            if line.as_bytes().get(3) != Some(&b'-') {
                return Ok((code, whole));
            }
        }
        Err(SendError::Later("Gmail's answer didn't end".into()))
    }
}

fn problem(code: u16, text: String) -> SendError {
    if (500..600).contains(&code) { SendError::Never(text) } else { SendError::Later(text) }
}

/// A message as it goes over: lines end as they should, those that begin with a dot have another,
/// and a dot alone ends it.
fn stuffed(raw: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(raw.len() + raw.len() / 60 + 8);
    for line in raw.split(|byte| *byte == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b".") {
            data.push(b'.');
        }
        data.extend_from_slice(line);
        data.extend_from_slice(b"\r\n");
    }
    // What comes after the last line's end isn't a line.
    if raw.ends_with(b"\n") {
        data.truncate(data.len() - 2);
    }
    data.extend_from_slice(b".\r\n");
    data
}
