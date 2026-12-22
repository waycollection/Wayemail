//! One account in the window: its mail, and the thread that keeps it in sync.

use crate::{outbox::Waiting, places, settings};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
use wayemail_auth::ClientFile;
use wayemail_store::{Store, View};
use wayemail_sync::{Command, Event, Worker};
use waykit::SharedString;

/// How an account's sync is doing.
#[derive(Clone, PartialEq)]
pub enum Health {
    Good,
    First { done: u32, total: u32 },
    Offline,
    SignInAgain,
    NoKeyring,
    Problem(SharedString),
}

pub struct Held {
    pub address: String,
    /// For what's drawn and done.
    pub store: Store,
    /// A second connection, for what takes longer: that's read in the background.
    pub reader: Arc<Mutex<Store>>,
    pub worker: Option<Worker>,
    pub health: Health,
    pub unread: HashMap<View, u32>,
    pub labels: Vec<String>,
    /// What's written and isn't out yet.
    pub waiting: Vec<Waiting>,
}

impl Held {
    /// Opens an account's mail, and starts syncing it if there's a client to do it with.
    pub fn open(address: &str, client: Option<&ClientFile>) -> Result<Self, String> {
        let file = places::mail(address).map_err(|error| format!("There's nowhere to keep mail: {error}"))?;
        let mut held = Self::open_file(address, &file)?;
        held.worker = client.map(|client| {
            wayemail_sync::start(client.clone(), wayemail_auth::Account { address: address.into() }, file)
        });
        Ok(held)
    }

    pub fn open_file(address: &str, file: &PathBuf) -> Result<Self, String> {
        let open = || Store::open(file).map_err(|error| format!("The mail kept here can't be opened: {error}"));
        Ok(Self {
            address: address.into(),
            store: open()?,
            reader: Arc::new(Mutex::new(open()?)),
            worker: None,
            health: Health::Good,
            unread: HashMap::new(),
            labels: Vec::new(), waiting: Vec::new(),
        })
    }

    pub fn send(&self, command: Command) {
        if let Some(worker) = &self.worker {
            worker.commands.send(command).ok();
        }
    }

    /// Takes in how the sync is doing. Gives back what else it said.
    pub fn listen(&mut self) -> Vec<Event> {
        let events: Vec<Event> = match &self.worker {
            Some(worker) => worker.events.try_iter().collect(),
            None => return Vec::new(),
        };
        let mut rest = Vec::new();
        for event in events {
            match event {
                Event::Progress { done, total } => self.health = Health::First { done, total },
                Event::Offline => self.health = Health::Offline,
                Event::UpToDate => self.health = Health::Good,
                Event::SignInAgain => self.health = Health::SignInAgain,
                Event::NoKeyring => self.health = Health::NoKeyring,
                Event::Problem(what) => self.health = Health::Problem(what.into()),
                event => rest.push(event),
            }
        }
        rest
    }
}

/// The settings of an account that's held.
pub fn settings_of<'a>(accounts: &'a [settings::Account], address: &str) -> Option<&'a settings::Account> {
    accounts.iter().find(|account| account.address == address)
}
