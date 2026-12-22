//! The thread that keeps one account in sync.

use crate::{Event, SyncError, bodies, pass, pass::attend};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    thread,
    time::{Duration, Instant, SystemTime},
};
use wayemail_auth::{AccessToken, Account, AuthError, ClientFile, RefreshToken};
use wayemail_imap::{Client, ImapError, Mailbox, TlsStream};
use wayemail_store::Store;

/// Until new mail is told of at once (IDLE), it's looked for this often.
const LOOK_EVERY: Duration = Duration::from_secs(30);

/// Bodies are kept for mail this recent.
const KEEP: Duration = Duration::from_secs(365 * 24 * 60 * 60);

/// Few at a time, so that what's asked for meanwhile isn't kept waiting.
const BODIES: u32 = 10;

/// A token about to end isn't used any more.
const MARGIN: Duration = Duration::from_secs(5 * 60);

pub enum Command {
    /// Something was done here, or the user asks for new mail.
    SyncNow,
    /// Someone waits to read this message.
    Fetch(u64),
    Stop,
}

pub struct Worker {
    pub commands: Sender<Command>,
    pub events: Receiver<Event>,
}

/// Starts keeping an account in sync. It ends when told to, or when the worker is dropped.
pub fn start(client: ClientFile, account: Account, database: PathBuf) -> Worker {
    let (commands, orders) = mpsc::channel();
    let (teller, events) = mpsc::channel();
    thread::spawn(move || {
        let tell = |event| {
            teller.send(event).ok();
        };
        let mut store = match Store::open(&database) {
            Ok(store) => store,
            Err(error) => {
                tell(Event::Problem(format!("The mail on this computer can't be opened: {error}")));
                return;
            }
        };
        let mut session = Session::new(client, account);
        run(&mut || Ok(Box::new(session.connect()?)), &mut store, &orders, &tell);
    });
    Worker { commands, events }
}

/// Connects once, for looking at an account from outside a worker.
pub fn connect(client: ClientFile, account: Account) -> Result<Client<TlsStream>, SyncError> {
    Session::new(client, account).connect()
}

/// Signs in to Gmail, with a token as fresh as it needs to be.
struct Session {
    client: ClientFile,
    account: Account,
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
}

impl Orders<'_> {
    fn take(&mut self, command: Command) -> Result<(), SyncError> {
        match command {
            Command::SyncNow => Ok(()),
            Command::Fetch(msgid) => {
                self.wanted.push(msgid);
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

    /// Waits until something is asked for, or the time is up.
    fn wait(&mut self, time: Duration) -> Result<(), SyncError> {
        match self.commands.recv_timeout(time) {
            Ok(command) => self.take(command),
            Err(RecvTimeoutError::Timeout) => Ok(()),
            Err(RecvTimeoutError::Disconnected) => Err(SyncError::Stopped),
        }
    }
}

pub(crate) fn run(connect: Connect<'_>, store: &mut Store, commands: &Receiver<Command>, tell: &dyn Fn(Event)) {
    let mut orders = Orders { commands, wanted: Vec::new(), taken: Vec::new() };
    let mut failures = 0;
    let mut last = None;
    loop {
        let error = match stay(connect, store, &mut orders, &mut failures, &mut last, tell) {
            Ok(never) => match never {},
            Err(error) => error,
        };
        let event = match &error {
            SyncError::Stopped => return,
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
fn stay(
    connect: Connect<'_>,
    store: &mut Store,
    orders: &mut Orders<'_>,
    failures: &mut u32,
    last: &mut Option<SyncError>,
    tell: &dyn Fn(Event),
) -> Result<std::convert::Infallible, SyncError> {
    let mut mailbox = connect()?;
    loop {
        pass(&mut *mailbox, store, &mut || orders.now(), tell)?;
        *last = None;
        tell(Event::UpToDate);
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
        let since = now.saturating_sub(KEEP).as_secs().cast_signed();
        let began = Instant::now();
        while bodies(&mut *mailbox, store, since, BODIES, tell)? {
            attend(&mut *mailbox, store, &orders.now()?, tell)?;
            // Many bodies take long: new mail is looked for in between.
            if began.elapsed() > LOOK_EVERY {
                break;
            }
        }
        // Only now: a connection that always drops at the same body is no better for its passes.
        *failures = 0;
        if began.elapsed() <= LOOK_EVERY {
            orders.wait(LOOK_EVERY)?;
        }
    }
}
