//! One pass over a folder: what was done here goes there, and what changed there comes here.

use crate::{Event, SyncError, readable, snippet};
use wayemail_imap::{ImapError, Mailbox};
use wayemail_store::{Folder, Header, Store, SyncState};

/// How many numbers are asked for at once. Some have no message any more.
const BATCH: u32 = 500;

/// More broken messages than this in one batch, and it's something else that's wrong.
const MOST_BROKEN: u32 = 20;

/// How many messages one command does something to.
const MANY: usize = 200;

/// How many messages that never came are asked for again in one pass.
const MEND: usize = 50;

/// A body bigger than this comes only when its message is opened.
const BIG: u32 = 5 * 1024 * 1024;

/// Makes a folder the same here as at Gmail, except for bodies. Between batches, `urgent` says which
/// messages someone is waiting to read.
pub fn pass(
    mailbox: &mut dyn Mailbox,
    store: &mut Store,
    folder: Folder,
    urgent: &mut dyn FnMut() -> Result<Vec<u64>, SyncError>,
    tell: &dyn Fn(Event),
) -> Result<(), SyncError> {
    let Some(there) = mailbox.open(folder)? else {
        return Ok(());
    };
    let known = store.state(folder)?;
    if known.as_ref().is_some_and(|state| state.uidvalidity != there.uidvalidity) {
        store.forget_uids(folder)?;
    }
    // What was moved here by now has a number there, or was renumbered. What still has none after
    // this is gone.
    let moved = store.without_uid(folder)?;
    attend(mailbox, store, &urgent()?, tell)?;

    let mut state = match store.state(folder)? {
        Some(state) => state,
        None => {
            let state = SyncState {
                uidvalidity: there.uidvalidity,
                modseq: there.modseq,
                highest_uid: there.uidnext - 1,
                backfilled_to: Some(there.uidnext),
            };
            store.set_state(folder, &state)?;
            state
        }
    };

    // New mail.
    while state.highest_uid + 1 < there.uidnext {
        let from = state.highest_uid + 1;
        let to = (there.uidnext - 1).min(state.highest_uid.saturating_add(BATCH));
        let mut found = headers(mailbox, folder, from, to)?;
        store.put_headers(folder, &found)?;
        state.highest_uid = to;
        store.set_state(folder, &state)?;
        found.retain(|header| !header.seen && header.labels.iter().any(|label| label == "\\Inbox"));
        if folder == Folder::AllMail && !found.is_empty() {
            // Someone wrote again: what's put off until later is news now.
            for header in &found {
                store.snooze(header.thrid, None)?;
            }
            tell(Event::NewMail(found));
        }
        tell(Event::Changed);
        attend(mailbox, store, &urgent()?, tell)?;
    }

    // What changed about the rest. What isn't here yet comes as it is by then.
    if state.modseq != there.modseq {
        let changes = mailbox.changed_since(folder, state.modseq)?;
        for change in &changes {
            store.update_flags(folder, change.uid, change.seen, change.starred, &change.labels)?;
        }
        // The number from before asking: what changed meanwhile comes again rather than never.
        state.modseq = there.modseq;
        store.set_state(folder, &state)?;
        if !changes.is_empty() {
            tell(Event::Changed);
        }
    }

    // The first sync, from new to old.
    while let Some(reached) = state.backfilled_to {
        if reached <= 1 {
            state.backfilled_to = None;
            store.set_state(folder, &state)?;
            tell(Event::Changed);
            break;
        }
        let from = reached.saturating_sub(BATCH).max(1);
        store.put_headers(folder, &headers(mailbox, folder, from, reached - 1)?)?;
        state.backfilled_to = Some(from);
        store.set_state(folder, &state)?;
        if folder == Folder::AllMail {
            // Those before it may be here from an earlier time: they come again.
            let done = store.uids(folder)?.into_iter().filter(|uid| *uid >= from).count();
            tell(Event::Progress { done: done as u32, total: there.exists });
        }
        tell(Event::Changed);
        attend(mailbox, store, &urgent()?, tell)?;
    }

    // What's gone, and what never came.
    let here = store.uids(folder)?;
    if here.len() != there.exists as usize {
        let still = mailbox.all_uids(folder)?;
        if still.is_empty() && there.exists > 0 {
            return Err(SyncError::Problem("Gmail's answer wasn't understood: no messages where there are some".into()));
        }
        let missing: Vec<u32> = still
            .iter()
            .copied()
            .filter(|uid| *uid <= state.highest_uid && here.binary_search(uid).is_err())
            .take(MEND)
            .collect();
        let gone: Vec<u32> = here.into_iter().filter(|uid| still.binary_search(uid).is_err()).collect();
        if !gone.is_empty() {
            store.remove_uids(folder, &gone)?;
            tell(Event::Changed);
        }
        for uid in missing {
            match mailbox.headers(folder, uid, uid) {
                Ok(found) if found.is_empty() => {}
                Ok(found) => {
                    store.put_headers(folder, &found)?;
                    tell(Event::Changed);
                }
                // Still broken.
                Err(ImapError::Refused(_)) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    let still = store.without_uid(folder)?;
    let gone: Vec<u64> = moved.into_iter().filter(|msgid| still.contains(msgid)).collect();
    if !gone.is_empty() {
        store.remove(&gone)?;
        tell(Event::Changed);
    }
    Ok(())
}

/// Headers from one number to another. Where Google can't give one, the others still come.
fn headers(mailbox: &mut dyn Mailbox, folder: Folder, from: u32, to: u32) -> Result<Vec<Header>, SyncError> {
    let (mut found, mut refused) = (Vec::new(), 0);
    let mut ranges = vec![(from, to)];
    while let Some((from, to)) = ranges.pop() {
        match mailbox.headers(folder, from, to) {
            Ok(headers) => found.extend(headers),
            Err(ImapError::Refused(why)) if from == to => {
                refused += 1;
                if refused > MOST_BROKEN {
                    return Err(SyncError::Problem(why));
                }
            }
            Err(ImapError::Refused(_)) => {
                let middle = from + (to - from) / 2;
                ranges.extend([(from, middle), (middle + 1, to)]);
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(found)
}

/// What can't wait: sends what was done here, and gets the bodies someone is waiting for.
pub fn attend(
    mailbox: &mut dyn Mailbox,
    store: &mut Store,
    urgent: &[u64],
    tell: &dyn Fn(Event),
) -> Result<(), SyncError> {
    let mut waiting = Vec::new();
    for queued in store.queued(crate::now())? {
        // Without a number for now, it waits for one.
        if let Some((folder, uid)) = store.place_of(queued.msgid)? {
            waiting.push((queued, folder, uid));
        }
    }
    // The same done to many messages goes as one.
    let mut groups: Vec<_> = waiting
        .chunk_by(|(one, folder, _), (next, other, _)| one.action == next.action && folder == other)
        .flat_map(|group| group.chunks(MANY))
        .rev()
        .collect();
    while let Some(group) = groups.pop() {
        let (first, folder, _) = &group[0];
        let ids: Vec<i64> = group.iter().map(|(queued, ..)| queued.id).collect();
        let mut uids: Vec<u32> = Vec::with_capacity(group.len());
        for (queued, folder, uid) in group {
            // An action before this may have moved it.
            if store.place_of(queued.msgid)? == Some((*folder, *uid)) {
                uids.push(*uid);
            }
        }
        if uids.len() < group.len() {
            if group.len() > 1 {
                let (one, other) = group.split_at(group.len() / 2);
                groups.extend([other, one]);
            }
            continue;
        }
        match mailbox.apply(*folder, &uids, &first.action) {
            Ok(()) => store.done(&ids)?,
            // Not now, or not clear: it waits for the next time, and those after it with it, so
            // that they stay in order.
            Err(ImapError::Busy(_) | ImapError::Protocol(_)) => break,
            Err(ImapError::Disconnected | ImapError::SignInRefused) => return Err(SyncError::Offline),
            // Some of them can't be done: which?
            Err(ImapError::Refused(_)) if group.len() > 1 => {
                let (one, other) = group.split_at(group.len() / 2);
                groups.extend([other, one]);
            }
            Err(ImapError::Refused(why)) => {
                store.undo(&ids)?;
                tell(Event::ActionRefused { msgid: first.msgid, why });
                tell(Event::Changed);
            }
        }
    }
    for &msgid in urgent {
        if store.body(msgid)?.is_none() && store.place_of(msgid)?.is_some() {
            fetch(mailbox, store, msgid)?;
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
    for &msgid in &missing {
        fetch(mailbox, store, msgid)?;
    }
    if !missing.is_empty() {
        tell(Event::Changed);
    }
    Ok(missing.len() == limit as usize)
}

/// What a message's attachments are called, to be searched.
fn names(read: &crate::Readable) -> String {
    read.attachments.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(" ")
}

/// Keeps by when a message wants something. What's sent to many always ends soon: that's not one.
fn note_deadline(store: &mut Store, msgid: u64, text: &str) -> Result<(), SyncError> {
    if let Some((sent, false)) = store.sent_at(msgid)?
        // On the day after its last hour, clocks everywhere agree that it's over.
        && let Some(deadline) = crate::deadline(text, sent, 0)
    {
        store.set_deadline(msgid, Some(deadline))?;
    }
    Ok(())
}

/// Has some of the mail that's here and can't be searched yet be so. Says whether there's more.
pub fn index(store: &mut Store, limit: u32) -> Result<bool, SyncError> {
    let missing = store.unindexed(limit)?;
    for msgid in &missing {
        let read = store.body(*msgid)?.map(|raw| readable(&raw)).unwrap_or_default();
        store.index(*msgid, &read.text, &names(&read))?;
        note_deadline(store, *msgid, &read.text)?;
    }
    Ok(missing.len() == limit as usize)
}

/// Keeps a message that came.
pub(crate) fn keep(store: &mut Store, msgid: u64, raw: &[u8]) -> Result<(), SyncError> {
    let read = readable(raw);
    store.put_body(msgid, raw, &snippet(&read.text), &read.text, &names(&read))?;
    note_deadline(store, msgid, &read.text)
}

fn fetch(mailbox: &mut dyn Mailbox, store: &mut Store, msgid: u64) -> Result<(), SyncError> {
    let Some((folder, uid)) = store.place_of(msgid)? else {
        return Ok(());
    };
    match mailbox.body(folder, uid) {
        Ok(Some(raw)) => {
            keep(store, msgid, &raw)?;
        }
        // Gone, or broken: noted, or it'd be asked for again and again.
        Ok(None) | Err(ImapError::Refused(_)) => store.no_body(msgid)?,
        Err(error) => return Err(error.into()),
    }
    Ok(())
}
