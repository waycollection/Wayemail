//! What's done to whole threads.

use wayemail_store::{Action, Header, View};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verb {
    Archive,
    /// To the inbox, from the archive, Spam or Trash.
    Inbox,
    Delete,
    Spam,
    Star,
    Unstar,
    Read,
    Unread,
    Label(String, bool),
}

impl Verb {
    /// Whether a thread leaves `view` by it.
    pub fn leaves(&self, view: &View) -> bool {
        match self {
            Self::Archive => *view == View::Inbox,
            Self::Inbox => matches!(view, View::Archived | View::Spam | View::Trash),
            Self::Delete => *view != View::Trash,
            Self::Spam => *view != View::Spam,
            Self::Unstar => *view == View::Starred,
            Self::Label(label, false) => matches!(view, View::Label(shown) if shown == label),
            _ => false,
        }
    }

    /// Whether it waits a moment, to be undone.
    pub fn waits(&self) -> bool {
        !matches!(self, Self::Star | Self::Unstar | Self::Read | Self::Unread)
    }

    /// What was done to this many conversations.
    pub fn done(&self, count: usize) -> String {
        let what = match self {
            Self::Archive => "archived".into(),
            Self::Inbox => "moved to the inbox".into(),
            Self::Delete => "moved to Trash".into(),
            Self::Spam => "marked as spam".into(),
            Self::Star => "starred".into(),
            Self::Unstar => "unstarred".into(),
            Self::Read => "marked as read".into(),
            Self::Unread => "marked as unread".into(),
            Self::Label(label, true) => format!("labeled “{label}”"),
            Self::Label(label, false) => format!("no longer labeled “{label}”"),
        };
        if count == 1 { format!("Conversation {what}") } else { format!("{count} conversations {what}") }
    }
}

/// What doing `verb` to a thread does to its messages (oldest first). As in Gmail, a star or an
/// unread mark given to a thread goes to its newest message.
pub fn actions(messages: &[Header], verb: &Verb) -> Vec<(u64, Action)> {
    let newest = messages.len().saturating_sub(1);
    messages
        .iter()
        .enumerate()
        .filter_map(|(at, message)| {
            let has = |label: &str| message.labels.iter().any(|known| known == label);
            let action = match verb {
                Verb::Archive => has("\\Inbox").then_some(Action::Archive),
                // What one wrote oneself was never in it.
                Verb::Inbox => (!has("\\Inbox") && !has("\\Sent") && !has("\\Draft")).then_some(Action::Inbox),
                Verb::Delete => Some(Action::Delete),
                Verb::Spam => Some(Action::Spam),
                Verb::Star => (at == newest && !message.starred).then_some(Action::Star(true)),
                Verb::Unstar => message.starred.then_some(Action::Star(false)),
                Verb::Read => (!message.seen).then_some(Action::Read(true)),
                Verb::Unread => (at == newest && message.seen).then_some(Action::Read(false)),
                Verb::Label(label, on) => (has(label) != *on).then(|| Action::Label(label.clone(), *on)),
            };
            action.map(|action| (message.msgid, action))
        })
        .collect()
}

/// What to go to when `gone` leave the list: the first after them that stays, else the last
/// before.
pub fn after<T: PartialEq + Copy>(threads: &[T], gone: &dyn Fn(T) -> bool) -> Option<T> {
    let last = threads.iter().rposition(|thread| gone(*thread))?;
    let stays = |thread: &&T| !gone(**thread);
    threads[last + 1..].iter().find(stays).or_else(|| threads[..last].iter().rev().find(stays)).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread() -> Vec<Header> {
        let mail = |msgid, seen, starred, label: &str| Header {
            msgid,
            seen,
            starred,
            labels: (!label.is_empty()).then(|| label.into()).into_iter().collect(),
            ..Default::default()
        };
        vec![mail(1, true, true, ""), mail(2, false, true, "\\Inbox"), mail(3, false, false, "\\Inbox"), mail(4, true, false, "\\Sent")]
    }

    #[test]
    fn only_what_changes_something_is_done() {
        let does = |verb| actions(&thread(), &verb);
        assert_eq!(does(Verb::Archive), [(2, Action::Archive), (3, Action::Archive)]);
        assert_eq!(does(Verb::Inbox), [(1, Action::Inbox)]);
        assert_eq!(does(Verb::Delete).len(), 4);
        assert_eq!(does(Verb::Read), [(2, Action::Read(true)), (3, Action::Read(true))]);
        assert_eq!(does(Verb::Unstar), [(1, Action::Star(false)), (2, Action::Star(false))]);
        assert_eq!(does(Verb::Star), [(4, Action::Star(true))]);
        assert_eq!(does(Verb::Unread), [(4, Action::Read(false))]);
        assert_eq!(does(Verb::Label("\\Inbox".into(), true)).len(), 2);
        assert_eq!(actions(&[], &Verb::Star), []);
    }

    #[test]
    fn next_selection_after_archive() {
        let next = |threads: &[u64], gone: &[u64]| after(threads, &|thread| gone.contains(&thread));
        assert_eq!(next(&[1, 2, 3], &[2]), Some(3));
        assert_eq!(next(&[1, 2, 3], &[3]), Some(2));
        assert_eq!(next(&[1, 2, 3, 4], &[1, 3]), Some(4));
        assert_eq!(next(&[1, 2, 3, 4], &[2, 3, 4]), Some(1));
        assert_eq!(next(&[1], &[1]), None);
        assert_eq!(next(&[1, 2], &[9]), None);
    }

    #[test]
    fn what_was_done_reads_well() {
        assert_eq!(Verb::Archive.done(1), "Conversation archived");
        assert_eq!(Verb::Delete.done(12), "12 conversations moved to Trash");
    }
}
