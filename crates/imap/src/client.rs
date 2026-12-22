//! The connection: commands go out, answers come in.

use crate::{
    ImapError, Result,
    parse::{literal, values},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rustls_platform_verifier::ConfigVerifierExt as _;
use std::{
    io::{BufRead as _, BufReader, ErrorKind, Read, Write},
    net::{TcpStream, ToSocketAddrs as _},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use wayemail_auth::AccessToken;
use wayemail_store::Folder;

const PATIENCE: Duration = Duration::from_secs(60);

/// Gmail takes mail up to 50 MB. More than this in one piece isn't mail.
const LONGEST: usize = 128 * 1024 * 1024;

/// What Gmail says when the same may well work later.
const BUSY: &[&str] = &[
    "[UNAVAILABLE]", "[OVERQUOTA]", "[THROTTLED]", "[INUSE]", "[LIMIT]", "[SERVERBUG]",
    "TOO MANY SIMULTANEOUS", "SYSTEM ERROR", "TEMPORARY", "TRY AGAIN", "BANDWIDTH LIMITS",
];

fn says(why: &str, any: &[&str]) -> bool {
    let why = why.to_ascii_uppercase();
    any.iter().any(|words| why.contains(words))
}

pub type TlsStream = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

pub struct Client<S: Read + Write> {
    stream: BufReader<S>,
    commands: u32,
    /// What the folders are called, once that was asked.
    pub(crate) names: Option<Names>,
    pub(crate) opened: Option<Folder>,
    /// What each folder's numbers were good for when it was opened last.
    pub(crate) validity: std::collections::HashMap<Folder, u32>,
}

/// The folders' names: they depend on the user's language.
#[derive(Clone, Default)]
pub(crate) struct Names {
    pub all: Option<Vec<u8>>,
    pub spam: Option<Vec<u8>>,
    pub trash: Option<Vec<u8>>,
    pub drafts: Option<Vec<u8>>,
}

/// Connects to Gmail's IMAP.
pub fn connect() -> Result<Client<TlsStream>> {
    Client::new(secure("imap.gmail.com", 993)?)
}

/// A connection with the server's certificate checked as the system does.
pub fn secure(host: &'static str, port: u16) -> Result<TlsStream> {
    let failed = |error: rustls::Error| ImapError::Protocol(error.to_string());
    let config = rustls::ClientConfig::with_platform_verifier().map_err(failed)?;
    let name = host.try_into().map_err(|_| ImapError::Protocol("a bad host name".into()))?;
    let session = rustls::ClientConnection::new(Arc::new(config), name).map_err(failed)?;
    let addresses = (host, port).to_socket_addrs().map_err(lost)?;
    let stream = addresses
        .into_iter()
        .find_map(|address| TcpStream::connect_timeout(&address, Duration::from_secs(10)).ok())
        .ok_or(ImapError::Disconnected)?;
    stream.set_read_timeout(Some(PATIENCE)).map_err(lost)?;
    stream.set_write_timeout(Some(PATIENCE)).map_err(lost)?;
    stream.set_nodelay(true).ok();
    Ok(rustls::StreamOwned::new(session, stream))
}

/// Whether the computer slept since then: the clock went on, and the time spent awake didn't.
pub fn slept((awake, clock): (Instant, SystemTime)) -> bool {
    clock.elapsed().is_ok_and(|elapsed| elapsed > awake.elapsed() + Duration::from_secs(30))
}

fn lost(_: std::io::Error) -> ImapError {
    ImapError::Disconnected
}

impl<S: Read + Write> Client<S> {
    /// Speaks IMAP over a stream, once the server has greeted.
    pub fn new(stream: S) -> Result<Self> {
        let mut client = Self {
            stream: BufReader::new(stream),
            commands: 0,
            names: None,
            opened: None,
            validity: Default::default(),
        };
        let greeting = client.answer()?;
        if !greeting.starts_with(b"* OK") {
            return Err(ImapError::Protocol("no greeting".into()));
        }
        Ok(client)
    }

    pub fn authenticate(&mut self, address: &str, token: &AccessToken) -> Result<()> {
        let who = STANDARD.encode(format!("user={address}\x01auth=Bearer {}\x01\x01", token.secret()));
        match self.command(&format!("AUTHENTICATE XOAUTH2 {who}")) {
            Err(ImapError::Refused(why)) if says(&why, &["AUTHENTICATIONFAILED", "AUTHORIZATIONFAILED", "EXPIRED", "INVALID CREDENTIALS"]) => {
                Err(ImapError::SignInRefused)
            }
            other => other.map(|_| ()),
        }
    }

    pub fn capabilities(&mut self) -> Result<Vec<String>> {
        let answers = self.command("CAPABILITY")?;
        let words = answers.iter().filter_map(|answer| answer.strip_prefix(b"CAPABILITY"));
        Ok(words
            .flat_map(values)
            .map(|word| String::from_utf8_lossy(word.bytes()).into_owned())
            .collect())
    }

    /// Sends a command and waits until it's done. Gives the answers before that, without their
    /// `* `.
    pub(crate) fn command(&mut self, command: &str) -> Result<Vec<Vec<u8>>> {
        self.commands += 1;
        let tag = format!("w{} ", self.commands);
        self.send(&format!("{tag}{command}\r\n"))?;
        let mut answers = Vec::new();
        loop {
            let mut answer = self.answer()?;
            if answer.starts_with(b"* BYE") {
                return Err(ImapError::Disconnected);
            } else if answer.starts_with(b"* ") {
                answer.drain(..2);
                answers.push(answer);
            } else if answer.starts_with(b"+") {
                // Only ever why signing in failed: an empty line has it go on to say so.
                self.send("\r\n")?;
            } else if let Some(result) = answer.strip_prefix(tag.as_bytes()) {
                let text = String::from_utf8_lossy(result);
                let (result, why) = text.trim_end().split_once(' ').unwrap_or((text.trim_end(), ""));
                return match result.to_ascii_uppercase().as_str() {
                    "OK" => Ok(answers),
                    "NO" if says(why, BUSY) => Err(ImapError::Busy(why.into())),
                    "NO" => Err(ImapError::Refused(why.into())),
                    _ => Err(ImapError::Protocol(why.into())),
                };
            }
        }
    }

    /// Waits until something happens in the open folder, or until `patience` has passed; `stop` is
    /// looked at each time the stream's own patience runs out. Says whether something did.
    pub fn idle(&mut self, patience: Duration, stop: &dyn Fn() -> bool) -> Result<bool> {
        self.commands += 1;
        let tag = format!("w{} ", self.commands);
        self.send(&format!("{tag}IDLE\r\n"))?;
        let (began, mut looked) = (Instant::now(), (Instant::now(), SystemTime::now()));
        let (mut line, mut happened, mut ending) = (Vec::new(), false, false);
        loop {
            match self.stream.read_until(b'\n', &mut line) {
                Ok(0) => return Err(ImapError::Disconnected),
                Ok(_) if !line.ends_with(b"\n") => return Err(ImapError::Disconnected),
                Ok(_) => {
                    if line.starts_with(b"* BYE") {
                        return Err(ImapError::Disconnected);
                    } else if let Some(result) = line.strip_prefix(tag.as_bytes()) {
                        return match result.starts_with(b"OK") {
                            true => Ok(happened),
                            false => Err(ImapError::Refused(String::from_utf8_lossy(result).trim().into())),
                        };
                    }
                    let text = String::from_utf8_lossy(&line).to_ascii_uppercase();
                    happened |= [" EXISTS", " EXPUNGE", " FETCH", "VANISHED"].iter().any(|what| text.contains(what));
                    line.clear();
                }
                // Nothing said for a while. What came of a line so far stays in it.
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    // Asked to end, a server that's still there answers. After the computer slept
                    // the connection only looks alive.
                    if ending || slept(looked) {
                        return Err(ImapError::Disconnected);
                    }
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => return Err(ImapError::Disconnected),
            }
            looked = (Instant::now(), SystemTime::now());
            if !ending && (happened || stop() || began.elapsed() >= patience) {
                ending = true;
                self.send("DONE\r\n")?;
            }
        }
    }

    /// Puts a message in a folder. Gives the folder's validity and the message's number there.
    pub(crate) fn append(&mut self, start: &str, raw: &[u8]) -> Result<Option<(u32, u32)>> {
        let (_, result) = self.with_literal(start, raw)?;
        // `[APPENDUID 1 42]`
        let mut numbers = result.split("[APPENDUID ").nth(1).unwrap_or_default().split([' ', ']']);
        let mut number = || numbers.next()?.parse().ok();
        Ok(number().zip(number()))
    }

    /// Sends a command that ends with a text given as it is, whatever is in it.
    pub(crate) fn literal(&mut self, start: &str, text: &[u8]) -> Result<Vec<Vec<u8>>> {
        self.with_literal(start, text).map(|(answers, _)| answers)
    }

    fn with_literal(&mut self, start: &str, text: &[u8]) -> Result<(Vec<Vec<u8>>, String)> {
        self.commands += 1;
        let tag = format!("w{} ", self.commands);
        self.send(&format!("{tag}{start} {{{}}}\r\n", text.len()))?;
        let (mut given, mut answers) = (false, Vec::new());
        loop {
            let mut answer = self.answer()?;
            if answer.starts_with(b"+") && !given {
                given = true;
                let stream = self.stream.get_mut();
                stream.write_all(text).and_then(|()| stream.write_all(b"\r\n")).and_then(|()| stream.flush()).map_err(lost)?;
            } else if answer.starts_with(b"* BYE") {
                return Err(ImapError::Disconnected);
            } else if answer.starts_with(b"* ") {
                answer.drain(..2);
                answers.push(answer);
            } else if let Some(result) = answer.strip_prefix(tag.as_bytes()) {
                let text = String::from_utf8_lossy(result);
                let text = text.trim_end();
                return match text.strip_prefix("OK") {
                    Some(why) => Ok((answers, why.to_owned())),
                    None => Err(ImapError::Refused(text.trim_start_matches("NO ").into())),
                };
            }
        }
    }

    fn send(&mut self, text: &str) -> Result<()> {
        let stream = self.stream.get_mut();
        stream.write_all(text.as_bytes()).map_err(lost)?;
        stream.flush().map_err(lost)
    }

    /// One answer: a line, with the literals in it and what follows them.
    fn answer(&mut self) -> Result<Vec<u8>> {
        let mut answer = Vec::new();
        loop {
            let from = answer.len();
            let room = LONGEST.saturating_sub(from) as u64;
            self.stream.by_ref().take(room).read_until(b'\n', &mut answer).map_err(lost)?;
            let Some(line) = answer[from..].strip_suffix(b"\r\n") else {
                return Err(ImapError::Disconnected);
            };
            let Some(length) = literal(line) else {
                return Ok(answer);
            };
            if length > LONGEST - answer.len().min(LONGEST) {
                return Err(ImapError::Protocol("an answer that's too long".into()));
            }
            let read = self.stream.by_ref().take(length as u64).read_to_end(&mut answer).map_err(lost)?;
            if read < length {
                return Err(ImapError::Disconnected);
            }
        }
    }
}
