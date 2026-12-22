//! One pass over All Mail: what was done here goes there, and what changed there comes here.

use crate::{Event, SyncError, readable, snippet};
use wayemail_imap::{ImapError, Mailbox};
use wayemail_store::{Store, SyncState};

/// How many numbers are asked for at once. Some have no message any more.
const BATCH: u32 = 500;

/// A body bigger than this comes only when its message is opened.
const BIG: u32 = 5 * 1024 * 1024;

/// Makes the store the same as Gmail, except for bodies. Between batches, `urgent` says which
/// messages someone is waiting to read.
pub fn pass(
    mailbox: &mut dyn Mailbox,
    store: &mut Store,
    urgent: &mut dyn FnMut() -> Result<Vec<u64>, SyncError>,
    tell: &dyn Fn(Event),
) -> Result<(), SyncError> {
    let there = mailbox.select_all_mail()?;
    let known = store.state()?;
    if known.as_ref().is_some_and(|state| state.uidvalidity != there.uidvalidity) {
        store.forget_uids()?;
    }
    attend(mailbox, store, &urgent()?, tell)?;

    let mut state = match store.state()? {
        Some(state) => state,
        None => {
            let state = SyncState {
                uidvalidity: there.uidvalidity,
                modseq: there.modseq,
                highest_uid: there.uidnext - 1,
                backfilled_to: Some(there.uidnext),
            };
            store.set_state(&state)?;
            state
        }
    };

    // New mail.
    while state.highest_uid + 1 < there.uidnext {
        let from = state.highest_uid + 1;
        let to = (there.uidnext - 1).min(state.highest_uid.saturating_add(BATCH));
        store.put_headers(&mailbox.headers(from, to)?)?;
        state.highest_uid = to;
        store.set_state(&state)?;
        tell(Event::Changed);
        attend(mailbox, store, &urgent()?, tell)?;
    }

    // What changed about the rest. What isn't here yet comes as it is by then.
    if state.modseq != there.modseq {
        let changes = mailbox.changed_since(state.modseq)?;
        for change in &changes {
            store.update_flags(change.uid, change.seen, change.starred, &change.labels)?;
        }
        // The number from before asking: what changed meanwhile comes again rather than never.
        state.modseq = there.modseq;
        store.set_state(&state)?;
        if !changes.is_empty() {
            tell(Event::Changed);
        }
    }

    // The first sync, from new to old.
    while let Some(reached) = state.backfilled_to {
        if reached <= 1 {
            // Whatever has no number by now wasn't there.
            store.remove_without_uid()?;
            state.backfilled_to = None;
            store.set_state(&state)?;
            tell(Event::Changed);
            break;
        }
        let from = reached.saturating_sub(BATCH).max(1);
        store.put_headers(&mailbox.headers(from, reached - 1)?)?;
        state.backfilled_to = Some(from);
        store.set_state(&state)?;
        tell(Event::Progress { done: store.uids()?.len() as u32, total: there.exists });
        tell(Event::Changed);
        attend(mailbox, store, &urgent()?, tell)?;
    }

    // What's gone.
    let here = store.uids()?;
    if here.len() != there.exists as usize {
        let still = mailbox.all_uids()?;
        let gone: Vec<u32> = here.into_iter().filter(|uid| still.binary_search(uid).is_err()).collect();
        if !gone.is_empty() {
            store.remove_uids(&gone)?;
            tell(Event::Changed);
        }
    }
    Ok(())
}

/// What can't wait: sends what was done here, and gets the bodies someone is waiting for.
pub fn attend(
    mailbox: &mut dyn Mailbox,
    store: &mut Store,
    urgent: &[u64],
    tell: &dyn Fn(Event),
) -> Result<(), SyncError> {
    for queued in store.queued()? {
        // Without a number for now, it waits for one.
        let Some(uid) = store.uid_of(queued.msgid)? else {
            continue;
        };
        match mailbox.apply(uid, &queued.action) {
            Ok(()) => store.done(queued.id)?,
            Err(ImapError::Disconnected) => return Err(SyncError::Offline),
            Err(error) => {
                store.undo(queued.id)?;
                let why = match error {
                    ImapError::Refused(why) => why,
                    error => error.to_string(),
                };
                tell(Event::ActionRefused { msgid: queued.msgid, why });
                tell(Event::Changed);
            }
        }
    }
    for &msgid in urgent {
        if store.body(msgid)?.is_none()
            && let Some(uid) = store.uid_of(msgid)?
        {
            fetch(mailbox, store, msgid, uid)?;
            tell(Event::Changed);
        }
    }
    Ok(())
}

/// Gets some of the bodies that aren't kept yet, newest first. Says whether there are more.
pub fn bodies(
    mailbox: &mut dyn Mailbox,
    store: &mut Store,
    since: i64,
    limit: u32,
    tell: &dyn Fn(Event),
) -> Result<bool, SyncError> {
    let missing = store.missing_bodies(since, BIG, limit)?;
    for &(msgid, uid) in &missing {
        fetch(mailbox, store, msgid, uid)?;
    }
    if !missing.is_empty() {
        tell(Event::Changed);
    }
    Ok(missing.len() == limit as usize)
}

fn fetch(mailbox: &mut dyn Mailbox, store: &mut Store, msgid: u64, uid: u32) -> Result<(), SyncError> {
    // One that's gone is kept as empty until the pass that forgets it, or it'd be asked for
    // again and again.
    let raw = mailbox.body(uid)?.unwrap_or_default();
    store.put_body(msgid, &raw, &snippet(&readable(&raw).text))?;
    Ok(())
}
