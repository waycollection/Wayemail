//! The port on this computer that the browser comes back to.

use crate::AuthError;
use std::{
    io::{BufRead as _, BufReader, Read as _, Write as _},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const LOOK_EVERY: Duration = Duration::from_millis(20);

const DONE: &str = "You're signed in. You can close this page and go back to Wayemail.";
const NOT_DONE: &str = "Wayemail wasn't signed in. You can close this page and try again from Wayemail.";

pub struct Loopback {
    listener: TcpListener,
    port: u16,
}

impl Loopback {
    pub fn open() -> Result<Self, AuthError> {
        let open = || {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            listener.set_nonblocking(true)?;
            let port = listener.local_addr()?.port();
            Ok(Self { listener, port })
        };
        open().map_err(|error: std::io::Error| AuthError::Network(error.to_string()))
    }

    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Waits for the browser to bring the code for `state`.
    pub fn wait(&self, state: &str, patience: Duration, cancel: &AtomicBool) -> Result<String, AuthError> {
        let until = Instant::now() + patience;
        let (tell, told) = mpsc::channel();
        loop {
            // Each connection on a thread of its own: browsers open some they say nothing on.
            while let Ok((stream, _)) = self.listener.accept() {
                let (tell, state) = (tell.clone(), state.to_owned());
                thread::spawn(move || {
                    if let Some(answer) = answer(stream, &state) {
                        tell.send(answer).ok();
                    }
                });
            }
            if let Ok(answer) = told.recv_timeout(LOOK_EVERY) {
                return answer;
            }
            if cancel.load(Ordering::Relaxed) {
                return Err(AuthError::Cancelled);
            }
            if Instant::now() >= until {
                return Err(AuthError::TimedOut);
            }
        }
    }
}

/// Reads one request and replies to it. Nothing if it isn't the browser coming back.
fn answer(mut stream: TcpStream, state: &str) -> Option<Result<String, AuthError>> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok()?;
    let mut reader = BufReader::new(stream.try_clone().ok()?.take(16 * 1024));
    let mut first = String::new();
    reader.read_line(&mut first).ok()?;
    // The rest is read too, or closing would cut off the reply.
    let mut line = String::new();
    while reader.read_line(&mut line).ok()? > 2 {
        line.clear();
    }
    let path = first.strip_prefix("GET ")?.split(' ').next()?;
    let result = outcome(path, state);
    let (status, text) = match &result {
        Some(Ok(_)) => ("200 OK", DONE),
        Some(Err(_)) => ("200 OK", NOT_DONE),
        None => ("404 Not Found", ""),
    };
    let page = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Wayemail</title>\
         <body style=\"background:#000;color:#fff;font:16px system-ui;text-align:center;padding-top:30vh\">{text}"
    );
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Referrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{page}",
        page.len()
    )
    .ok();
    result
}

fn outcome(path: &str, state: &str) -> Option<Result<String, AuthError>> {
    let query = path.split_once('?')?.1;
    let part = |name: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, value)| decode(value))
    };
    let (code, error) = (part("code"), part("error"));
    if code.is_none() && error.is_none() {
        return None;
    }
    if part("state").as_deref() != Some(state) {
        return Some(Err(AuthError::WrongState));
    }
    Some(match (code, error) {
        (Some(code), None) => Ok(code),
        _ => Err(AuthError::Denied),
    })
}

fn decode(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        let hex = |at: usize| after.get(at).and_then(|digit| (*digit as char).to_digit(16));
        rest = match (first, hex(0), hex(1)) {
            (b'%', Some(high), Some(low)) => {
                bytes.push((high * 16 + low) as u8);
                &after[2..]
            }
            (b'+', ..) => {
                bytes.push(b' ');
                after
            }
            _ => {
                bytes.push(*first);
                after
            }
        };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Text as it can stand in an address.
pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (byte as char).to_string(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}
