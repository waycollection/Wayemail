//! What's written here on its way to Gmail: messages to send, and copies of drafts.

use crate::{Event, SyncError, now, worker::Session};
use wayemail_imap::{ImapError, Mailbox};
use wayemail_send::{Composed, SendError};
use wayemail_store::{Folder, Outgoing, Stands, Store};

/// A draft goes to Gmail once it wasn't changed for this long, in seconds.
const STILL: i64 = 4;

/// A message that may have been sent is looked for in Sent this often, and for this long.
const LOOK_AGAIN: i64 = 20;
const LOOK_FOR: i64 = 120;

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

/// Sends what's due. Each is sent once: if it can't be told whether one went out, it's looked for
/// in Sent, and what isn't there either is for the user to decide.
pub fn send(post: &mut dyn Post, mailbox: &mut dyn Mailbox, store: &mut Store, tell: &dyn Fn(Event)) -> Result<(), SyncError> {
    look_for_sent(mailbox, store, tell)?;
    while let Some(message) = store.hand_over(now())? {
        let id = message.id;
        match post.send(&message) {
            Ok(()) => {
                store.sent(id)?;
                tell(Event::Sent);
            }
            Err(SendError::Unclear) => {
                store.look_again(id, now() + LOOK_AGAIN)?;
                tell(Event::Changed);
                break;
            }
            Err(SendError::Later(why)) => {
                store.delay_outgoing(id, &why, now() + 30)?;
                tell(Event::Changed);
                // The others wouldn't fare better now.
                break;
            }
            // Asked with a fresh token: it won't take the next one either.
            Err(error @ (SendError::Never(_) | SendError::SignInRefused)) => {
                let why = error.to_string();
                store.stick(id, &why)?;
                tell(Event::NotSent { id, why });
            }
        }
    }
    Ok(())
}

/// Finds out about what was handed over without an answer, now or before Wayemail ended.
fn look_for_sent(mailbox: &mut dyn Mailbox, store: &mut Store, tell: &dyn Fn(Event)) -> Result<(), SyncError> {
    let unclear = store.outbox()?.into_iter().filter(|message| message.stands == Stands::HandedOver && message.due <= now());
    for message in unclear {
        let id = message.id;
        let found = match mailbox.search(Folder::AllMail, &format!("in:sent rfc822msgid:{}", message.message_id)) {
            Ok(uids) => !message.message_id.is_empty() && !uids.is_empty(),
            Err(ImapError::Disconnected | ImapError::SignInRefused) => return Err(SyncError::Offline),
            Err(_) => false,
        };
        if found {
            store.sent(id)?;
            tell(Event::Sent);
        } else if now() - message.tried < LOOK_FOR {
            store.look_again(id, now() + LOOK_AGAIN)?;
        } else {
            let why = "The connection was lost while it was being sent, and it isn't in Sent. It may have arrived all the same".to_owned();
            store.stick(id, &why)?;
            tell(Event::NotSent { id, why });
        }
    }
    Ok(())
}

/// Brings the copies of drafts at Gmail up to date.
pub fn drafts(mailbox: &mut dyn Mailbox, store: &mut Store, tell: &dyn Fn(Event)) -> Result<(), SyncError> {
    for copy in store.stale_copies()? {
        match mailbox.remove_draft(copy) {
            Err(ImapError::Disconnected | ImapError::SignInRefused) => return Err(SyncError::Offline),
            Err(ImapError::Busy(_)) => break,
            // Refused: it's gone already, or never was.
            _ => store.forget_copy(copy)?,
        }
    }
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
