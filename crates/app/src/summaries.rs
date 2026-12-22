//! Summaries, by a small model on this computer: getting it once, and a thread that works through
//! the mail while there's some.

use crate::places;
use sha2::{Digest as _, Sha256};
use std::{
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};
use wayemail_mind::Mind;
use wayemail_store::Store;
use wayemail_sync::now;

/// A file of the model: exactly this one, whatever is put in its place later.
struct Part {
    name: &'static str,
    address: &'static str,
    sha256: &'static str,
    size: u64,
}

/// Qwen3 0.6B, by Alibaba, under the Apache License 2.0. Of those tried, it said the least that
/// wasn't so.
const PARTS: [Part; 2] = [
    Part {
        name: "qwen3-0.6b-q4_k_m.gguf",
        address: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/50968a4468ef4233ed78cd7c3de230dd1d61a56b/Qwen3-0.6B-Q4_K_M.gguf",
        sha256: "ac2d97712095a558e31573f62f466a3f9d93990898b0ec79d7c974c1780d524a",
        size: 396705472,
    },
    Part {
        name: "qwen3-0.6b-tokenizer.json",
        address: "https://huggingface.co/Qwen/Qwen3-0.6B/resolve/c1899de289a04d12100db370d81485cdf75e47ca/tokenizer.json",
        sha256: "aeb13307a71acd8fe81861d94ad54ab689df773318809eed3cbe794b4492dae4",
        size: 11422654,
    },
];

/// Older mail than this isn't summed up, in seconds.
const SINCE: i64 = 30 * 24 * 60 * 60;

/// The model takes up to two gigabytes of memory: it's let go of after resting this long.
const REST: Duration = Duration::from_secs(45);

/// How it's doing, for the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Off,
    Getting { done: u64, whole: u64 },
    Ready,
    Failed(String),
}

pub enum News {
    State(State),
    /// Something new is to be shown.
    Changed,
}

enum Order {
    /// There may be new mail.
    Look,
    Accounts(Vec<PathBuf>),
}

/// The thread that does it. It ends when dropped.
pub struct Summaries {
    orders: Sender<Order>,
    pub news: Receiver<News>,
    stop: Arc<AtomicBool>,
}

impl Drop for Summaries {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// How much is downloaded, and whether it's here already.
pub fn size() -> (u64, bool) {
    let here = PARTS.iter().all(|part| std::fs::metadata(places::model().join(part.name)).is_ok_and(|about| about.len() == part.size));
    (PARTS.iter().map(|part| part.size).sum(), here)
}

impl Summaries {
    pub fn start(accounts: Vec<PathBuf>) -> Self {
        let (orders, ordered) = mpsc::channel();
        let (tell, news) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            // Whatever else runs goes first. What the model starts takes after this thread.
            // SAFETY: it takes and gives numbers only. On Linux it's about this thread alone.
            unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 19) };
            if let Err(why) = work(accounts, &ordered, &tell, &stopped) {
                tell.send(News::State(State::Failed(why))).ok();
            }
        });
        Self { orders, news, stop }
    }

    pub fn look(&self) {
        self.orders.send(Order::Look).ok();
    }

    pub fn set_accounts(&self, accounts: Vec<PathBuf>) {
        self.orders.send(Order::Accounts(accounts)).ok();
    }
}

fn work(mut accounts: Vec<PathBuf>, ordered: &Receiver<Order>, tell: &Sender<News>, stop: &AtomicBool) -> Result<(), String> {
    let folder = places::model();
    let whole = PARTS.iter().map(|part| part.size).sum();
    let mut before = 0;
    for part in &PARTS {
        get(part, &folder, stop, &|done| {
            tell.send(News::State(State::Getting { done: before + done, whole })).ok();
        })?;
        before += part.size;
    }
    if stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    tell.send(News::State(State::Ready)).ok();
    let mut mind: Option<Mind> = None;
    let mut rested = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let mut did = false;
        for file in &accounts {
            did |= some(file, &mut mind, &folder, tell, stop)?;
        }
        if did {
            rested = Instant::now();
            continue;
        }
        if rested.elapsed() > REST {
            mind = None;
        }
        match ordered.recv_timeout(Duration::from_secs(if mind.is_some() { 10 } else { 120 })) {
            Ok(Order::Look) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Order::Accounts(new)) => accounts = new,
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
}

/// Sums up some of an account's mail. Says whether there was any.
fn some(file: &Path, mind: &mut Option<Mind>, folder: &Path, tell: &Sender<News>, stop: &AtomicBool) -> Result<bool, String> {
    // Gone with its account.
    if !file.exists() {
        return Ok(false);
    }
    let problem = |error: wayemail_store::Error| error.to_string();
    let mut store = Store::open(file).map_err(problem)?;
    let waiting = store.unsummarized(now() - SINCE, 8).map_err(problem)?;
    for msgid in &waiting {
        if stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let about = store.about(*msgid).map_err(problem)?;
        let text = store.body(*msgid).map_err(problem)?.map(|raw| wayemail_sync::readable(&raw).text);
        let summary = match (about, text) {
            (Some((from, subject, _)), Some(text)) => {
                let mind = match mind {
                    Some(mind) => mind,
                    None => {
                        let opened = Mind::open(&folder.join(PARTS[0].name), &folder.join(PARTS[1].name));
                        mind.insert(opened.map_err(|error| format!("The model can't be opened: {error}"))?)
                    }
                };
                // One message that breaks it doesn't stop the others.
                mind.summarize(&from, &subject, &text, &|| stop.load(Ordering::Relaxed)).unwrap_or(None)
            }
            _ => None,
        };
        // Cut short, it's not an answer.
        if stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        store.set_summary(*msgid, summary.as_deref()).map_err(problem)?;
        if summary.is_some() {
            tell.send(News::Changed).ok();
        }
    }
    Ok(!waiting.is_empty())
}

/// Gets a file, going on where it stopped before, and checks that it's the one meant.
fn get(part: &Part, folder: &Path, stop: &AtomicBool, tell: &dyn Fn(u64)) -> Result<(), String> {
    let whole = folder.join(part.name);
    if std::fs::metadata(&whole).is_ok_and(|about| about.len() == part.size) {
        return Ok(());
    }
    let wrong = |error: &dyn std::fmt::Display| format!("The model couldn't be downloaded: {error}");
    std::fs::create_dir_all(folder).map_err(|error| wrong(&error))?;
    let piece = folder.join(format!("{}.part", part.name));
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&piece).map_err(|error| wrong(&error))?;
    // One that was just switched off may still be at it, for as long as its last read takes.
    if file.try_lock().is_err() {
        return Err("The last download is still ending. Try again in a moment".into());
    }
    let mut done = file.metadata().map_err(|error| wrong(&error))?.len();
    if done < part.size {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(20))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(60 * 60))).build().into();
        let mut reply = agent.get(part.address).header("Range", format!("bytes={done}-")).call().map_err(|error| wrong(&error))?;
        if reply.status().as_u16() != 206 && done > 0 {
            // It gives all of it again.
            file.set_len(0).map_err(|error| wrong(&error))?;
            done = 0;
        }
        let mut from = reply.body_mut().as_reader();
        let mut bytes = vec![0; 256 * 1024];
        let mut told = Instant::now();
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let read = from.read(&mut bytes).map_err(|error| wrong(&error))?;
            if read == 0 {
                break;
            }
            file.write_all(&bytes[..read]).map_err(|error| wrong(&error))?;
            done += read as u64;
            if done > part.size {
                break;
            }
            if told.elapsed() > Duration::from_millis(250) {
                tell(done);
                told = Instant::now();
            }
        }
    }
    drop(file);
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(&piece).map_err(|error| wrong(&error))?, &mut hash).map_err(|error| wrong(&error))?;
    let hash: String = hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
    if hash != part.sha256 {
        // Not to be gone on with: from the start next time, unless there's only more to come.
        if done >= part.size {
            std::fs::remove_file(&piece).ok();
            return Err("What was downloaded isn't the model that was meant. Try again".into());
        }
        return Err("The download stopped early. Try again to go on".into());
    }
    std::fs::rename(&piece, &whole).map_err(|error| wrong(&error))
}

/// Takes the model off this computer.
pub fn remove() {
    std::fs::remove_dir_all(places::model()).ok();
}

/// Has the model leave half of the processor to everything else.
pub fn leave_room() {
    const VARIABLE: &str = "RAYON_NUM_THREADS";
    let cores = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
    if std::env::var_os(VARIABLE).is_none() {
        // SAFETY: called at the start of `main`, before there's another thread to read the
        // environment meanwhile.
        unsafe { std::env::set_var(VARIABLE, (cores / 2).clamp(1, 6).to_string()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_isnt_the_one_meant_is_thrown_away() {
        let folder = tempfile::tempdir().unwrap();
        // The hash is of "abc".
        let sha256 = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let part = Part { name: "x", address: "http://127.0.0.1:1/", sha256, size: 3 };
        let piece = folder.path().join("x.part");
        std::fs::write(&piece, "abd").unwrap();
        assert!(get(&part, folder.path(), &AtomicBool::new(false), &|_| ()).is_err());
        assert!(!piece.exists());
        std::fs::write(&piece, "abc").unwrap();
        get(&part, folder.path(), &AtomicBool::new(false), &|_| ()).unwrap();
        assert_eq!(std::fs::read(folder.path().join("x")).unwrap(), b"abc");
    }
}
