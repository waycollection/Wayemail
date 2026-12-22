//! What's done to whole threads.

use wayemail_store::{Action, Header};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Archive,
    Delete,
    Star,
    Unstar,
    Read,
    Unread,
}

/// What doing `verb` to a thread does to its messages (oldest first). As in Gmail, a star or an
/// unread mark given to a thread goes to its newest message.
pub fn actions(messages: &[Header], verb: Verb) -> Vec<(u64, Action)> {
    let newest = messages.len().saturating_sub(1);
    messages
        .iter()
        .enumerate()
        .filter_map(|(at, message)| {
            let action = match verb {
                Verb::Archive => message.labels.iter().any(|label| label == "\\Inbox").then_some(Action::Archive),
                Verb::Delete => Some(Action::Delete),
                Verb::Star => (at == newest && !message.starred).then_some(Action::Star(true)),
                Verb::Unstar => message.starred.then_some(Action::Star(false)),
                Verb::Read => (!message.seen).then_some(Action::Read(true)),
                Verb::Unread => (at == newest && message.seen).then_some(Action::Read(false)),
            };
            action.map(|action| (message.msgid, action))
        })
        .collect()
}

/// The thread to go to when `gone` leaves the list: the one after it, else the one before.
pub fn after(threads: &[u64], gone: u64) -> Option<u64> {
    let at = threads.iter().position(|thread| *thread == gone)?;
    threads.get(at + 1).or_else(|| threads.get(at.checked_sub(1)?)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread() -> Vec<Header> {
        let mail = |msgid, seen, starred, inbox: bool| Header {
            msgid,
            seen,
            starred,
            labels: inbox.then(|| "\\Inbox".into()).into_iter().collect(),
            ..Default::default()
        };
        vec![mail(1, true, true, false), mail(2, false, true, true), mail(3, false, false, true)]
    }

    #[test]
    fn only_what_changes_something_is_done() {
        let does = |verb| actions(&thread(), verb);
        assert_eq!(does(Verb::Archive), [(2, Action::Archive), (3, Action::Archive)]);
        assert_eq!(does(Verb::Delete).len(), 3);
        assert_eq!(does(Verb::Read), [(2, Action::Read(true)), (3, Action::Read(true))]);
        assert_eq!(does(Verb::Unstar), [(1, Action::Star(false)), (2, Action::Star(false))]);
        assert_eq!(does(Verb::Star), [(3, Action::Star(true))]);
        assert_eq!(does(Verb::Unread), []);
        assert_eq!(actions(&thread()[..1], Verb::Unread), [(1, Action::Read(false))]);
        assert_eq!(actions(&[], Verb::Star), []);
    }

    #[test]
    fn next_selection_after_archive() {
        assert_eq!(after(&[1, 2, 3], 2), Some(3));
        assert_eq!(after(&[1, 2, 3], 3), Some(2));
        assert_eq!(after(&[1], 1), None);
        assert_eq!(after(&[1, 2], 9), None);
    }
}
