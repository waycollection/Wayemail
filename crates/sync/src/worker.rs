//! The thread that keeps one account in sync.

use crate::{Event, SyncError, asked::fetch_asked, bodies, now, outbox, pass, pass::{attend, index}, sort};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use wayemail_auth::{AccessToken, Account, AuthError, ClientFile, RefreshToken};
use wayemail_imap::{Client, ImapError, Mailbox, TlsStream, slept};
use wayemail_store::{Folder, Store};

/// New mail is told of at once (IDLE). It's looked for as well: this often, or more so while
/// nothing can tell.
const LOOK_EVERY: Duration = Duration::from_secs(5 * 60);
const LOOK_UNTOLD: Duration = Duration::from_secs(30);

/// Servers let go of a connection that idles for half an hour.
const IDLE_FOR: Duration = Duration::from_secs(25 * 60);

/// Bodies are kept for mail this recent.
const KEEP: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// Few at a time, so that what's asked for meanwhile isn't kept waiting.
const BODIES: u32 = 10;

/// A token about to end isn't used any more.
const MARGIN: Duration = Duration::from_secs(5 * 60);

pub enum Command {
    /// Something was done here, or the user asks for new mail.
    SyncNow,
    /// Something is waiting to be sent, or will be: when is looked at again.
    Nudge,
    /// Someone waits to read this message.
    Fetch(u64),
    /// Has Gmail search, also what isn't kept here.
    Search(String),
    Stop,
}

pub struct Worker {
    commands: Sender<Command>,
    /// Messages to get at once.
    asked: Sender<u64>,
    pub events: Receiver<Event>,
    stop: Arc<AtomicBool>,
}

impl Worker {
    pub fn send(&self, command: Command) {
        match command {
            Command::Fetch(msgid) => self.asked.send(msgid).unwrap_or_else(|_| {
                self.commands.send(Command::Fetch(msgid)).ok();
            }),
            command => {
                self.commands.send(command).ok();
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.commands.send(Command::Stop).ok();
    }
}

/// Starts keeping an account in sync. It ends when told to, or when the worker is dropped.
pub fn start(client: ClientFile, account: Account, database: PathBuf) -> Worker {
    let (commands, orders) = mpsc::channel();
    let (teller, events) = mpsc::channel();
    let (stop, told) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let mut watcher = Some(Watcher {
        session: Session::new(client.clone(), account.clone()),
        commands: commands.clone(),
        stop: stop.clone(),
        told: told.clone(),
    });
    let (ask, asked) = mpsc::channel();
    {
        let mut session = Session::new(client.clone(), account.clone());
        let (database, later, teller) = (database.clone(), commands.clone(), teller.clone());
        thread::spawn(move || {
            // Without a store there's nothing to get, and the sync says so.
            if let Ok(mut store) = Store::open(&database) {
                fetch_asked(&mut || Ok(Box::new(session.connect()?)), &mut store, &asked, &later, &|event| {
                    teller.send(event).ok();
                });
            }
        });
    }
    thread::spawn(move || {
        let mut store = match Store::open(&database) {
            Ok(store) => store,
            Err(error) => {
                teller.send(Event::Problem(format!("The mail on this computer can't be opened: {error}"))).ok();
                return;
            }
        };
        let watcher = std::cell::RefCell::new(&mut watcher);
        let tell = |event| {
            // Once a pass went well, so that a problem is met, and told of, by one thread only.
            if event == Event::UpToDate
                && let Some(watcher) = watcher.borrow_mut().take()
            {
                thread::spawn(move || watcher.run());
            }
            teller.send(event).ok();
        };
        let me = account.address.clone();
        let mut post = outbox::Gmail(Session::new(client.clone(), account.clone()));
        let mut session = Session::new(client, account);
        run(&mut || Ok(Box::new(session.connect()?)), &mut post, &me, &mut store, &orders, &told, &tell);
    });
    Worker { commands, asked: ask, events, stop }
}

/// A second connection, which only waits to be told that something happened.
struct Watcher {
    session: Session,
    commands: Sender<Command>,
    stop: Arc<AtomicBool>,
    /// Whether it's there to be told.
    told: Arc<AtomicBool>,
}

impl Watcher {
    fn run(mut self) {
        let mut failures = 0;
        while !self.stop.load(Ordering::Relaxed) {
            let error = match self.watch(&mut failures) {
                Ok(()) => return,
                Err(error) => error,
            };
            self.told.store(false, Ordering::Relaxed);
            if matches!(error, SyncError::SignInAgain | SyncError::NoKeyring) {
                return;
            }
            failures += 1;
            // In pieces, to end soon after being told to.
            let until = Instant::now() + backoff(failures);
            while Instant::now() < until && !self.stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(500));
            }
        }
    }

    fn watch(&mut self, failures: &mut u32) -> Result<(), SyncError> {
        let mut client = self.session.connect()?;
        client.open(Folder::AllMail)?;
        self.told.store(true, Ordering::Relaxed);
        // What happened while nothing was watching.
        self.commands.send(Command::SyncNow).ok();
        loop {
            let stop = || self.stop.load(Ordering::Relaxed);
            let happened = client.idle(IDLE_FOR, &stop)?;
            *failures = 0;
            if stop() || (happened && self.commands.send(Command::SyncNow).is_err()) {
                return Ok(());
            }
        }
    }
}

/// Connects once, for looking at an account from outside a worker.
pub fn connect(client: ClientFile, account: Account) -> Result<Client<TlsStream>, SyncError> {
    Session::new(client, account).connect()
}

/// Signs in to Gmail, with a token as fresh as it needs to be.
pub(crate) struct Session {
    client: ClientFile,
    pub account: Account,
    lasting: Option<RefreshToken>,
    token: Option<AccessToken>,
}

impl Session {
    fn new(client: ClientFile, account: Account) -> Self {
        Self { client, account, lasting: None, token: None }
    }

    fn connect(&mut self) -> Result<Client<TlsStream>, SyncError> {
        let fresh = self.token.as_ref().is_none_or(|token| token.expires_at < Instant::now() + MARGIN);
        if fresh {
            self.refresh()?;
        }
        match self.sign_in() {
            // It may have been taken back early: once more, with a new one.
            Err(ImapError::SignInRefused) if !fresh => {
                self.refresh()?;
                Ok(self.sign_in()?)
            }
            other => Ok(other?),
        }
    }

    fn sign_in(&self) -> Result<Client<TlsStream>, ImapError> {
        let token = self.token.as_ref().ok_or(ImapError::SignInRefused)?;
        let mut client = wayemail_imap::connect()?;
        client.authenticate(&self.account.address, token)?;
        Ok(client)
    }

    /// A token that's good for a while yet.
    pub fn token(&mut self) -> Result<&AccessToken, SyncError> {
        if self.token.as_ref().is_none_or(|token| token.expires_at < Instant::now() + MARGIN) {
            self.refresh()?;
        }
        self.token.as_ref().ok_or(SyncError::SignInAgain)
    }

    fn refresh(&mut self) -> Result<(), SyncError> {
        let failed = |error: AuthError| match error {
            AuthError::Network(_) => SyncError::Offline,
            AuthError::Revoked => SyncError::SignInAgain,
            AuthError::NoKeyring => SyncError::NoKeyring,
            error => SyncError::Problem(error.to_string()),
        };
        if self.lasting.is_none() {
            self.lasting = wayemail_auth::load(&self.account).map_err(failed)?;
        }
        let lasting = self.lasting.as_ref().ok_or(SyncError::SignInAgain)?;
        self.token = Some(wayemail_auth::refresh(&self.client, lasting).map_err(failed)?);
        Ok(())
    }
}

/// How long to wait after failing this many times in a row.
pub(crate) fn backoff(failures: u32) -> Duration {
    let longest = Duration::from_secs(300);
    1_u64
        .checked_shl(failures.saturating_sub(1))
        .map_or(longest, |seconds| Duration::from_secs(seconds).min(longest))
}

pub(crate) type Connect<'a> = &'a mut dyn FnMut() -> Result<Box<dyn Mailbox>, SyncError>;

/// What was asked for and isn't done yet.
struct Orders<'a> {
    commands: &'a Receiver<Command>,
    wanted: Vec<u64>,
    /// Handed out last, and perhaps not got yet.
    taken: Vec<u64>,
    searches: Vec<String>,
    /// Everything's to be looked at, not only what was asked for.
    whole: bool,
}

impl Orders<'_> {
    fn take(&mut self, command: Command) -> Result<(), SyncError> {
        match command {
            Command::SyncNow => {
                self.whole = true;
                Ok(())
            }
            Command::Nudge => Ok(()),
            Command::Fetch(msgid) => {
                self.wanted.push(msgid);
                Ok(())
            }
            Command::Search(words) => {
                // Only the last one is still looked at.
                self.searches = vec![words];
                Ok(())
            }
            Command::Stop => Err(SyncError::Stopped),
        }
    }

    /// Everything asked for since the last time, which has been seen to if this is called again.
    fn now(&mut self) -> Result<Vec<u64>, SyncError> {
        self.taken.clear();
        loop {
            match self.commands.try_recv() {
                Ok(command) => self.take(command)?,
                Err(TryRecvError::Empty) => {
                    self.taken = std::mem::take(&mut self.wanted);
                    return Ok(self.taken.clone());
                }
                Err(TryRecvError::Disconnected) => return Err(SyncError::Stopped),
            }
        }
    }

    /// Waits until something is asked for, or the time is up. Says whether something was.
    fn wait(&mut self, time: Duration) -> Result<bool, SyncError> {
        match self.commands.recv_timeout(time) {
            Ok(command) => self.take(command).map(|()| true),
            Err(RecvTimeoutError::Timeout) => Ok(false),
            Err(RecvTimeoutError::Disconnected) => Err(SyncError::Stopped),
        }
    }
}

pub(crate) fn run(
    connect: Connect<'_>,
    post: &mut dyn outbox::Post,
    me: &str,
    store: &mut Store,
    commands: &Receiver<Command>,
    told: &AtomicBool,
    tell: &dyn Fn(Event),
) {
    let mut orders = Orders { commands, wanted: Vec::new(), taken: Vec::new(), searches: Vec::new(), whole: false };
    let mut failures = 0;
    let mut last = None;
    loop {
        let error = match stay(connect, post, me, store, &mut orders, &mut failures, &mut last, told, tell) {
            Ok(never) => match never {},
            Err(error) => error,
        };
        let event = match &error {
            SyncError::Stopped => return,
            SyncError::Slept => continue,
            SyncError::SignInAgain => {
                tell(Event::SignInAgain);
                return;
            }
            // Asking for the keyring's password again and again would only be a nuisance.
            SyncError::NoKeyring => {
                tell(Event::NoKeyring);
                return;
            }
            SyncError::Offline => Event::Offline,
            SyncError::Problem(what) => Event::Problem(what.clone()),
        };
        // Said once, not each time it's tried again.
        if last.as_ref() != Some(&error) {
            tell(event);
            last = Some(error);
        }
        failures += 1;
        // What was being got when it failed is still wanted.
        let taken = std::mem::take(&mut orders.taken);
        orders.wanted.extend(taken);
        if orders.wait(backoff(failures)).is_err() {
            return;
        }
    }
}

/// Connects, and keeps syncing for as long as that goes well.
#[allow(clippy::too_many_arguments)]
fn stay(
    connect: Connect<'_>,
    post: &mut dyn outbox::Post,
    me: &str,
    store: &mut Store,
    orders: &mut Orders<'_>,
    failures: &mut u32,
    last: &mut Option<SyncError>,
    told: &AtomicBool,
    tell: &dyn Fn(Event),
) -> Result<std::convert::Infallible, SyncError> {
    let mut mailbox = connect()?;
    loop {
        for folder in Folder::ALL {
            pass(&mut *mailbox, store, folder, &mut || orders.now(), tell)?;
        }
        *last = None;
        tell(Event::UpToDate);
        errands(&mut *mailbox, store, orders, tell)?;
        outbox::send(post, &mut *mailbox, store, tell)?;
        outbox::drafts(&mut *mailbox, store, tell)?;
        // Works through what's new: none of it takes long at a time.
        while sort(store, me)? {
            attend(&mut *mailbox, store, &orders.now()?, tell)?;
            tell(Event::Changed);
        }
        while index(store, 40)? {
            attend(&mut *mailbox, store, &orders.now()?, tell)?;
        }
        let since = now() - KEEP.as_secs().cast_signed();
        let began = Instant::now();
        while bodies(&mut *mailbox, store, since, BODIES, tell)? {
            attend(&mut *mailbox, store, &orders.now()?, tell)?;
            errands(&mut *mailbox, store, orders, tell)?;
            outbox::send(post, &mut *mailbox, store, tell)?;
            // Many bodies take long: new mail is looked for in between.
            if began.elapsed() > LOOK_UNTOLD {
                break;
            }
        }
        // Only now: a connection that always drops at the same body is no better for its passes.
        *failures = 0;
        if began.elapsed() > LOOK_UNTOLD {
            continue;
        }
        let look = Instant::now() + if told.load(Ordering::Relaxed) { LOOK_EVERY } else { LOOK_UNTOLD };
        // Until it's time to look, or something is asked for: seeing to what's due meanwhile.
        loop {
            wake(store, tell)?;
            let due = [store.next_due(now())?, store.next_outgoing(now())?, outbox::next_draft(store)?].into_iter().flatten().min();
            let due = due.map(|due| Duration::from_secs((due - now()).max(0).unsigned_abs()));
            let left = look.saturating_duration_since(Instant::now());
            let wait = left.min(due.unwrap_or(left)).min(LOOK_UNTOLD);
            let before = (Instant::now(), SystemTime::now());
            let asked = orders.wait(wait)?;
            if slept(before) {
                return Err(SyncError::Slept);
            }
            // Quick to do, and someone's waiting: before everything else is looked at.
            errands(&mut *mailbox, store, orders, tell)?;
            let whole = asked && std::mem::take(&mut orders.whole);
            if whole || Instant::now() >= look {
                break;
            }
            attend(&mut *mailbox, store, &orders.now()?, tell)?;
            outbox::send(post, &mut *mailbox, store, tell)?;
            outbox::drafts(&mut *mailbox, store, tell)?;
        }
    }
}

/// Searches at Gmail.
fn errands(mailbox: &mut dyn Mailbox, store: &mut Store, orders: &mut Orders<'_>, tell: &dyn Fn(Event)) -> Result<(), SyncError> {
    while let Some(words) = orders.searches.pop() {
        let threads = match mailbox.search(Folder::AllMail, &words) {
            Ok(mut uids) => {
                uids.sort_unstable();
                // The newest are enough to look through.
                let uids = &uids[uids.len().saturating_sub(1000)..];
                store.threads_of(Folder::AllMail, uids)?
            }
            Err(ImapError::Disconnected) => {
                orders.searches.push(words);
                return Err(SyncError::Offline);
            }
            Err(_) => vec![],
        };
        tell(Event::Found { words, threads });
    }
    Ok(())
}

/// Puts back in the inbox what was snoozed until now.
fn wake(store: &mut Store, tell: &dyn Fn(Event)) -> Result<(), SyncError> {
    let woken = store.snoozed_until(now())?;
    for thrid in &woken {
        store.snooze(*thrid, None)?;
    }
    if !woken.is_empty() {
        tell(Event::Changed);
        tell(Event::Woken(woken));
    }
    Ok(())
}
