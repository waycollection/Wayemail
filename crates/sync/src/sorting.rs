//! How likely a message matters, from who it's from, how it was sent, and what the user did with
//! that sender's mail before. Nothing leaves the computer, and everything has a reason that's shown.

use crate::SyncError;
use std::collections::HashMap;
use wayemail_store::{Habits, Store, Unsorted};

/// From here on it's shown as important.
pub const IMPORTANT: f32 = 0.7;

/// How many are worked out at once, so that nothing else waits long.
const BATCH: u32 = 400;

/// What a subject says when something is wanted, in the languages most mail here is in.
const ASKS: [&str; 26] = [
    "urgent", "action required", "action needed", "security alert", "verify your", "password", "suspicious", "payment failed",
    "payment due", "past due", "overdue", "invoice due", "final notice", "deadline", "due today", "due tomorrow", "expires today",
    "interview", "offer letter", "admission decision", "appointment", "signature requested", "عاجل", "موعد", "مطلوب", "تنبيه أمني",
];

/// How likely it matters, and why.
pub fn priority(message: &Unsorted, habits: &Habits) -> (f32, String) {
    // What each thing says, and how much for or against.
    let mut signs: Vec<(f32, &str)> = Vec::new();
    let begin = if message.bulk { 0.12 } else { 0.42 };
    if message.answered {
        signs.push((0.35, "You wrote in this conversation"));
    }
    if habits.written >= 3 {
        signs.push((0.35, "You often write to them"));
    } else if habits.written > 0 {
        signs.push((0.28, "You wrote to them before"));
    }
    if message.starred {
        signs.push((0.35, "You starred it"));
    }
    if message.important {
        signs.push((0.12, "Gmail marked it important"));
    }
    if message.to_me && !message.bulk {
        signs.push((0.08, "It's sent to you"));
    } else if !message.to_me && !message.bulk {
        signs.push((-0.1, "It isn't sent to you directly"));
    }
    if habits.replied > 0 {
        signs.push((0.2, "You answered them before"));
    }
    if habits.starred > 0 {
        signs.push((0.12, "You starred mail from them"));
    }
    let subject = message.subject.to_lowercase();
    if ASKS.iter().any(|ask| subject.contains(ask)) {
        // Newsletters say so of everything.
        signs.push((if message.bulk && !message.important { 0.15 } else { 0.3 }, "It asks for something"));
    }
    // What's done with their mail counts for more the more often it was.
    let ignored = habits.archived_unread + habits.deleted;
    let times = habits.opened + ignored;
    if times >= 3 {
        let share = (habits.opened as f32 + 1.) / (times as f32 + 2.);
        let sure = (times as f32 / 12.).min(1.);
        let by = (share - 0.5) * 0.8 * sure;
        signs.push((by, if by > 0. { "You usually open their mail" } else { "You usually put their mail away unread" }));
    }
    let whole = begin + signs.iter().map(|(by, _)| by).sum::<f32>();
    let strongest = signs.iter().filter(|(by, _)| (*by > 0.) == (whole >= 0.5)).max_by(|one, other| one.0.abs().total_cmp(&other.0.abs()));
    let reason = strongest.map_or(if message.bulk { "It's sent to many" } else { "" }, |(_, reason)| reason);
    (whole.clamp(0., 1.), reason.to_owned())
}

/// Works out the importance of some of the mail it isn't known of. Says whether there's more.
pub fn sort(store: &mut Store, me: &str) -> Result<bool, SyncError> {
    let unsorted = store.unsorted(me, BATCH)?;
    let mut known: HashMap<String, Habits> = HashMap::new();
    let mut found = Vec::with_capacity(unsorted.len());
    for message in &unsorted {
        let address = message.from_address.to_lowercase();
        let habits = match known.get(&address) {
            Some(habits) => *habits,
            None => {
                let habits = store.habits(&address)?;
                known.insert(address, habits);
                habits
            }
        };
        let (priority, reason) = priority(message, &habits);
        found.push((message.msgid, priority, reason));
    }
    store.set_priorities(&found)?;
    Ok(unsorted.len() == BATCH as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message() -> Unsorted {
        Unsorted { to_me: true, subject: "Hello".into(), ..Default::default() }
    }

    fn of(message: &Unsorted, habits: Habits) -> f32 {
        priority(message, &habits).0
    }

    #[test]
    fn people_come_before_newsletters() {
        let news = Unsorted { bulk: true, ..message() };
        assert!(of(&message(), Habits::default()) < IMPORTANT, "strangers aren't important by themselves");
        assert!(of(&news, Habits::default()) < 0.2);
        let written = Habits { written: 4, ..Default::default() };
        assert_eq!(priority(&message(), &written), (0.85, "You often write to them".into()));
        assert!(of(&Unsorted { answered: true, ..message() }, Habits::default()) >= IMPORTANT);
    }

    #[test]
    fn what_asks_for_something_stands_out() {
        let alert = |bulk, important| Unsorted { subject: "Security alert for you".into(), bulk, important, ..message() };
        assert!(of(&alert(false, false), Habits::default()) >= IMPORTANT);
        // "URGENT: 50% off".
        assert!(of(&alert(true, false), Habits::default()) < 0.5);
    }

    #[test]
    fn habits_are_learned() {
        let opens = Habits { opened: 12, ..Default::default() };
        let ignores = Habits { archived_unread: 6, deleted: 6, ..Default::default() };
        assert!(of(&message(), opens) >= IMPORTANT);
        assert!(of(&message(), ignores) < 0.3);
        assert_eq!(priority(&message(), &ignores).1, "You usually put their mail away unread");
        // Once or twice says nothing yet.
        assert_eq!(of(&message(), Habits { deleted: 2, ..Default::default() }), of(&message(), Habits::default()));
    }
}
