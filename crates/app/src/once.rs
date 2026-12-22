//! `wayemail --sync-once`: one pass from the terminal, to see how an account does. Prints numbers
//! only, never what's in the mail.

use crate::{places, settings::Settings};
use std::{error::Error, process::Command, sync::atomic::AtomicBool, time::Instant};
use wayemail_auth::{Account, ClientFile};
use wayemail_store::{Folder, Store, View};
use wayemail_sync::Event;

pub fn run() -> Result<(), Box<dyn Error>> {
    let client = ClientFile::read(&places::client_file())?;
    let mut settings = Settings::read(&places::settings());
    let account = match settings.accounts.first() {
        Some(account) => Account { address: account.address.clone() },
        None => {
            println!("Signing in: answer in the browser.");
            let (account, token) = wayemail_auth::sign_in(&client, None, &AtomicBool::new(false), |url| {
                if Command::new("xdg-open").arg(url).spawn().is_err() {
                    println!("Open this in a browser: {url}");
                }
            })?;
            wayemail_auth::save(&account, &token)?;
            settings.accounts.push(crate::settings::Account { address: account.address.clone(), ..Default::default() });
            settings.save(&places::settings())?;
            account
        }
    };
    let began = Instant::now();
    let mut mailbox = wayemail_sync::connect(client, account.clone()).map_err(|error| format!("{error:?}"))?;
    println!("Connected in {:?}", began.elapsed());
    println!("Capabilities: {}", mailbox.capabilities()?.join(" "));

    let mut store = Store::open(&places::mail(&account.address)?)?;
    let before = store.uids(Folder::AllMail)?.len();
    let began = Instant::now();
    let tell = |event: Event| match event {
        Event::Progress { done, total } => println!("{done} of {total}, {:?}", began.elapsed()),
        Event::ActionRefused { why, .. } => println!("Refused: {why}"),
        _ => {}
    };
    for folder in Folder::ALL {
        wayemail_sync::pass(&mut mailbox, &mut store, folder, &mut || Ok(vec![]), &tell).map_err(|error| format!("{error:?}"))?;
    }
    println!("Pass done in {:?}: {before} messages before, {} now", began.elapsed(), store.uids(Folder::AllMail)?.len());
    for view in [View::Inbox, View::Starred, View::Sent, View::Drafts, View::Archived, View::AllMail, View::Spam, View::Trash] {
        let threads = store.thread_ids(&view, Default::default())?.len();
        println!("{view:?}: {threads} threads, {} unread", store.unread(&view)?);
    }
    println!("{} labels", store.labels()?.len());
    Ok(())
}
