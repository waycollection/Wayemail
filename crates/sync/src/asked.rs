//! What someone is waiting to read comes on a connection of its own. The sync may be busy for
//! minutes with everything else.

use crate::{Command, Event, SyncError, pass::keep, worker::Connect};
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError, Sender},
    time::{Duration, Instant, SystemTime},
};
use wayemail_imap::{ImapError, Mailbox, slept};
use wayemail_store::{Folder, Store};

/// How long the connection is kept for the next message.
const KEPT: Duration = Duration::from_secs(120);

struct Line {
    mailbox: Box<dyn Mailbox>,
    /// The folder that's open, and what its numbers count from.
    open: Option<(Folder, u32)>,
    used: (Instant, SystemTime),
}

/// Gets messages as they're asked for, the last one first, until nobody can ask any more. What it
/// can't get is left to the sync, which knows how to wait and what to say of it.
pub(crate) fn fetch_asked(
    connect: Connect<'_>,
    store: &mut Store,
    asked: &Receiver<u64>,
    later: &Sender<Command>,
    tell: &dyn Fn(Event),
) {
    let mut line: Option<Line> = None;
    let mut wanted: Vec<u64> = Vec::new();
    loop {
        if wanted.is_empty() {
            match asked.recv_timeout(KEPT) {
                Ok(msgid) => wanted.push(msgid),
                Err(RecvTimeoutError::Timeout) => {
                    line = None;
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        wanted.extend(asked.try_iter());
        let Some(msgid) = wanted.pop() else {
            continue;
        };
        // After the computer slept, nobody is at the other end.
        if line.as_ref().is_some_and(|line| slept(line.used)) {
            line = None;
        }
        let kept = line.is_some();
        let mut got = get(connect, &mut line, store, msgid);
        if got.is_err() {
            line = None;
            // It may only have been dropped since the last time.
            if kept {
                got = get(connect, &mut line, store, msgid);
            }
        }
        match got {
            Ok(true) => tell(Event::Changed),
            Ok(false) => {
                later.send(Command::Fetch(msgid)).ok();
            }
            Err(_) => {
                line = None;
                later.send(Command::Fetch(msgid)).ok();
            }
        }
    }
}

/// Says whether the message is here now.
fn get(connect: Connect<'_>, line: &mut Option<Line>, store: &mut Store, msgid: u64) -> Result<bool, SyncError> {
    if store.body(msgid)?.is_some() {
        return Ok(true);
    }
    let Some((folder, uid)) = store.place_of(msgid)? else {
        return Ok(false);
    };
    let line = match line {
        Some(line) => line,
        None => line.insert(Line { mailbox: connect()?, open: None, used: (Instant::now(), SystemTime::now()) }),
    };
    line.used = (Instant::now(), SystemTime::now());
    let validity = match line.open {
        Some((open, validity)) if open == folder => validity,
        _ => {
            let Some(there) = line.mailbox.open(folder)? else {
                return Ok(false);
            };
            line.open = Some((folder, there.uidvalidity));
            there.uidvalidity
        }
    };
    // The numbers known here may be other messages' there: the sync finds out.
    if store.state(folder)?.is_none_or(|state| state.uidvalidity != validity) {
        return Ok(false);
    }
    match line.mailbox.body(folder, uid) {
        Ok(Some(raw)) => keep(store, msgid, &raw).map(|()| true),
        Ok(None) | Err(ImapError::Refused(_)) => Ok(false),
        Err(error) => Err(error.into()),
    }
}
