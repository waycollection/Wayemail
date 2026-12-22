//! What's written here on its way to Gmail: messages to send, and copies of drafts.

use crate::{Event, SyncError, now, worker::Session};
use wayemail_imap::{ImapError, Mailbox};
use wayemail_send::{Composed, SendError};
use wayemail_store::{Outgoing, Store};

/// A draft goes to Gmail once it wasn't changed for this long, in seconds.
const STILL: i64 = 4;

/// Not before the user has seen to it.
const NEVER: i64 = i64::MAX / 4;

/// Whoever takes messages to be sent.
pub trait Post {
    fn send(&mut self, message: &Outgoing) -> Result<(), SendError>;
}

pub struct Gmail(pub Session);

impl Post for Gmail {
    fn send(&mut self, message: &Outgoing) -> Result<(), SendError> {
        let address = self.0.account.address.clone();
        let token = self.0.token().map_err(|error| match error {
            SyncError::Problem(why) => SendError::Later(why),
            _ => SendError::Later("Not signed in to Gmail right now".into()),
        })?;
        let mut smtp = wayemail_send::connect()?;
        smtp.authenticate(&address, token)?;
        smtp.send(&message.sender, &message.recipients, &message.raw)?;
        smtp.quit();
        Ok(())
    }
}

/// Sends what's due.
pub fn send(post: &mut dyn Post, store: &mut Store, tell: &dyn Fn(Event)) -> Result<(), SyncError> {
    for message in store.outgoing(now())? {
        match post.send(&message) {
            Ok(()) => {
                store.take_outgoing(message.id)?;
                tell(Event::Sent);
            }
            Err(SendError::Never(why)) => {
                store.delay_outgoing(message.id, &why, NEVER)?;
                tell(Event::NotSent { id: message.id, why });
            }
            Err(error) => {
                store.delay_outgoing(message.id, &error.to_string(), now() + 30)?;
                // The others wouldn't fare better now.
                break;
            }
        }
    }
    Ok(())
}

/// Brings the copies of drafts at Gmail up to date.
pub fn drafts(mailbox: &mut dyn Mailbox, store: &mut Store, tell: &dyn Fn(Event)) -> Result<(), SyncError> {
    for draft in store.unsynced_drafts(now() - STILL)? {
        let raw = Composed::from_content(&draft.content).and_then(|composed| composed.raw(true).ok());
        let Some(raw) = raw else {
            // A file in it is gone: it stays here only.
            store.draft_synced(draft.id, draft.updated, draft.copy)?;
            continue;
        };
        match mailbox.put_draft(&raw, draft.copy) {
            Ok(copy) => store.draft_synced(draft.id, draft.updated, copy)?,
            Err(ImapError::Disconnected | ImapError::SignInRefused) => return Err(SyncError::Offline),
            Err(ImapError::Busy(_)) => break,
            // Too big, or the folder's hidden: kept here all the same.
            Err(_) => store.draft_synced(draft.id, draft.updated, draft.copy)?,
        }
        tell(Event::Changed);
    }
    Ok(())
}

/// When the next draft is to go.
pub fn next_draft(store: &Store) -> Result<Option<i64>, SyncError> {
    Ok(store.unsynced_drafts(i64::MAX / 2)?.first().map(|draft| draft.updated + STILL))
}
