//! Wayemail on the session bus: one instance (a second run hands what it was asked to the first),
//! and notifications of new mail, with what can be done about it on them.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError, mpsc},
};
use zbus::{blocking::Connection, fdo::RequestNameFlags, zvariant::Value};

const NAME: &str = "io.github.wayemail.Wayemail";
const PATH: &str = "/io/github/wayemail/Wayemail";
const NOTES: (&str, &str) = ("org.freedesktop.Notifications", "/org/freedesktop/Notifications");

/// What a notification is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    pub account: String,
    pub thrid: u64,
    pub msgid: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Open,
    Archive,
    Read,
    Reply,
}

/// What Wayemail is asked from outside its window. The token lets a window come forward.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    Show { token: String },
    Write { address: String, token: String },
    About { about: Option<About>, choice: Choice, token: String },
}

struct Own(mpsc::Sender<Asked>);

#[zbus::interface(name = "io.github.wayemail.Wayemail")]
impl Own {
    /// Brings the window forward, or with a `mailto:` address, opens a new message to it.
    fn open(&self, address: String, token: String) {
        self.0.send(if address.is_empty() { Asked::Show { token } } else { Asked::Write { address, token } }).ok();
    }
}

/// The token the launcher gave this run for bringing a window forward, if any.
pub fn token() -> String {
    std::env::var("XDG_ACTIVATION_TOKEN").or_else(|_| std::env::var("DESKTOP_STARTUP_ID")).unwrap_or_default()
}

/// A notification that's shown.
struct Note {
    about: Option<About>,
    /// Given just before what was picked, to bring the window forward with.
    token: String,
}

type Notes = Arc<Mutex<HashMap<u32, Note>>>;

/// Wayemail's place on the bus, for as long as it's kept.
pub struct Bus {
    connection: Connection,
    notes: Notes,
}

/// Another Wayemail is running already.
pub struct Taken;

/// Takes Wayemail's name on the bus. Without a bus there's nothing, and everything else works.
pub fn start(asked: mpsc::Sender<Asked>) -> Result<Option<Bus>, Taken> {
    start_as(NAME, asked)
}

fn start_as(name: &'static str, asked: mpsc::Sender<Asked>) -> Result<Option<Bus>, Taken> {
    let connection = zbus::blocking::connection::Builder::session()
        .and_then(|builder| builder.serve_at(PATH, Own(asked.clone())))
        .and_then(|builder| builder.build())
        // Not through the builder: it waits in line for a name that's taken, and says nothing.
        .and_then(|connection| connection.request_name_with_flags(name, RequestNameFlags::DoNotQueue.into()).map(|_| connection));
    let connection = match connection {
        Ok(connection) => connection,
        Err(zbus::Error::NameTaken) => return Err(Taken),
        Err(error) => {
            eprintln!("wayemail: the session bus isn't there ({error}), so there are no notifications");
            return Ok(None);
        }
    };
    let notes = Notes::default();
    listen(&connection, notes.clone(), asked);
    Ok(Some(Bus { connection, notes }))
}

/// Hands what this run was asked to the Wayemail that's running.
pub fn forward(address: &str) -> zbus::Result<()> {
    Connection::session()?.call_method(Some(NAME), PATH, Some(NAME), "Open", &(address, token())).map(|_| ())
}

/// Hears what's picked on notifications.
fn listen(connection: &Connection, notes: Notes, asked: mpsc::Sender<Asked>) {
    let connection = connection.clone();
    std::thread::spawn(move || {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(NOTES.0)
            .and_then(|rule| rule.path(NOTES.1))
            .map(|rule| rule.build());
        let Ok(rule) = rule else {
            return;
        };
        let Ok(signals) = zbus::blocking::MessageIterator::for_match_rule(rule, &connection, Some(64)) else {
            return;
        };
        for signal in signals.flatten() {
            let header = signal.header();
            let Some(name) = header.member() else {
                continue;
            };
            let mut notes = notes.lock().unwrap_or_else(PoisonError::into_inner);
            match name.as_str() {
                "ActivationToken" => {
                    if let Ok((id, token)) = signal.body().deserialize::<(u32, String)>()
                        && let Some(note) = notes.get_mut(&id)
                    {
                        note.token = token;
                    }
                }
                "ActionInvoked" => {
                    if let Ok((id, key)) = signal.body().deserialize::<(u32, String)>()
                        && let Some(note) = notes.get(&id)
                    {
                        let choice = match key.as_str() {
                            "archive" => Choice::Archive,
                            "read" => Choice::Read,
                            "reply" => Choice::Reply,
                            _ => Choice::Open,
                        };
                        let sent = asked.send(Asked::About { about: note.about.clone(), choice, token: note.token.clone() });
                        if sent.is_err() {
                            return;
                        }
                    }
                }
                "NotificationClosed" => {
                    if let Ok((id, _)) = signal.body().deserialize::<(u32, u32)>() {
                        notes.remove(&id);
                    }
                }
                _ => {}
            }
        }
    });
}

/// Text as notifications take it: some read marks in it.
fn plain(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

impl Bus {
    /// Tells of a message, or without `about`, of many. In a thread of its own, as whoever shows
    /// notifications may take its time.
    pub fn tell(&self, title: &str, body: &str, about: Option<About>) {
        let (connection, notes) = (self.connection.clone(), self.notes.clone());
        let (title, body) = (title.to_owned(), plain(body));
        std::thread::spawn(move || {
            let actions: &[&str] = match about {
                Some(_) => &["default", "Open", "archive", "Archive", "read", "Mark as read", "reply", "Reply"],
                None => &["default", "Open"],
            };
            let hints: HashMap<&str, Value<'_>> = HashMap::from([
                ("desktop-entry", Value::from("wayemail")),
                ("category", Value::from("email.arrived")),
                ("sound-name", Value::from("message-new-email")),
            ]);
            let what = ("Wayemail", 0_u32, "wayemail", title, body, actions, hints, -1_i32);
            let reply = connection.call_method(Some(NOTES.0), NOTES.1, Some(NOTES.0), "Notify", &what);
            if let Ok(id) = reply.and_then(|reply| reply.body().deserialize::<u32>()) {
                notes.lock().unwrap_or_else(PoisonError::into_inner).insert(id, Note { about, token: String::new() });
            }
        });
    }

    /// Takes away the notifications of messages that were seen to otherwise.
    pub fn forget(&self, seen: impl Fn(&About) -> bool) {
        let gone: Vec<u32> = {
            let notes = self.notes.lock().unwrap_or_else(PoisonError::into_inner);
            notes.iter().filter(|(_, note)| note.about.as_ref().is_some_and(&seen)).map(|(id, _)| *id).collect()
        };
        if gone.is_empty() {
            return;
        }
        let connection = self.connection.clone();
        std::thread::spawn(move || {
            for id in gone {
                connection.call_method(Some(NOTES.0), NOTES.1, Some(NOTES.0), "CloseNotification", &(id,)).ok();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two would each send what's on its way out.
    #[test]
    fn a_second_one_is_told_that_theres_one() {
        const NAME: &str = "io.github.wayemail.Test";
        let Ok(Some(_first)) = start_as(NAME, mpsc::channel().0) else {
            eprintln!("no session bus here: not tested");
            return;
        };
        assert!(matches!(start_as(NAME, mpsc::channel().0), Err(Taken)));
    }

    #[test]
    fn marks_in_mail_arent_marks_in_notifications() {
        assert_eq!(plain("<b>a & b</b>"), "&lt;b&gt;a &amp; b&lt;/b&gt;");
    }
}
