use super::*;
use crate::{asked::fetch_asked, outbox::{self, Post}, pass::attend, worker::{backoff, run}};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::Path,
    rc::Rc,
    sync::{atomic::AtomicBool, mpsc},
    time::Duration,
};
use wayemail_imap::{Changed, Mailbox, Selected};
use wayemail_send::{Composed, Person, SendError};
use wayemail_store::{Action, Folder, Header, Outgoing, Sort, Stands, Store, View};

// ---- The text of messages

fn mail_with(head: &str, body: &str) -> Vec<u8> {
    format!("Subject: x\r\nMIME-Version: 1.0\r\n{head}\r\n\r\n{body}").into_bytes()
}

#[test]
fn plain_part_wins() {
    let raw = mail_with(
        "Content-Type: multipart/alternative; boundary=b",
        "--b\r\nContent-Type: text/plain\r\n\r\nplain words\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>html words</p>\r\n--b--\r\n",
    );
    assert_eq!(readable(&raw).text, "plain words");
}

#[test]
fn html_only_becomes_text() {
    let raw = mail_with(
        "Content-Type: text/html; charset=utf-8",
        "<html><head><title>T</title><style>p{color:red}</style></head><body><script>alert(1)</script><p>Hello &amp; welcome</p><p>Bye</p></body></html>",
    );
    let text = readable(&raw).text;
    assert!(text.contains("Hello & welcome") && text.contains("Bye"), "{text}");
    for never in ["color", "alert", "<"] {
        assert!(!text.contains(never), "{text}");
    }
}

#[test]
fn html_comes_with_its_pictures() {
    let raw = mail_with(
        "Content-Type: multipart/related; boundary=b",
        "--b\r\nContent-Type: text/html\r\n\r\n<p>Look <img src=\"cid:pic@1\"></p>\r\n--b\r\nContent-Type: image/png; name=logo.png\r\nContent-ID: <pic@1>\r\nContent-Disposition: inline\r\nContent-Transfer-Encoding: base64\r\n\r\nQUJD\r\n--b--\r\n",
    );
    let read = readable(&raw);
    assert!(read.html.unwrap().contains("cid:pic@1"));
    assert_eq!(read.inline, [("pic@1".into(), b"ABC".to_vec())]);
    assert!(read.attachments.is_empty(), "{:?}", read.attachments);
    // Only text: nothing's made up for it.
    assert_eq!(readable(&mail_with("Content-Type: text/plain", "a < b")).html, None);
}

#[test]
fn broken_charset_still_reads() {
    let mut raw = mail_with("Content-Type: text/plain; charset=no-such-thing", "abc ");
    raw.extend_from_slice(b"\xff\xfe def");
    let text = readable(&raw).text;
    assert!(text.starts_with("abc") && text.ends_with("def"), "{text}");
}

#[test]
fn empty_message_is_empty_text() {
    assert_eq!(readable(b""), Readable::default());
    assert_eq!(readable(b"\r\n\r\n").text, "");
}

#[test]
fn snippet_cuts_between_characters() {
    assert_eq!(snippet("  one\r\n\r\n two\tthree "), "one two three");
    let long = "قهوة 👋🏽 ".repeat(60);
    let cut = snippet(&long);
    assert_eq!(cut.chars().count(), 140);
    assert!(long.starts_with(cut.trim_end()));
    // What newsletters pad their previews with.
    assert_eq!(snippet("Sale\u{34f}\u{200c}\u{a0}\u{ad}\u{200b} \u{feff}now"), "Sale now");
}

#[test]
fn attachments_are_named() {
    let raw = mail_with(
        "Content-Type: multipart/mixed; boundary=b",
        "--b\r\nContent-Type: text/plain\r\n\r\nhi\r\n--b\r\nContent-Type: application/pdf; name=\"a.pdf\"\r\nContent-Disposition: attachment\r\nContent-Transfer-Encoding: base64\r\n\r\nQUJD\r\n--b\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment\r\n\r\n12345\r\n--b--\r\n",
    );
    let read = readable(&raw);
    assert_eq!(read.text, "hi");
    assert_eq!(read.attachments, [("a.pdf".into(), 3), ("attachment".into(), 5)]);
}

// ---- A Gmail in memory

#[derive(Default)]
struct Gmail {
    mail: BTreeMap<u32, (Header, u64)>,
    /// Spam's and Trash's.
    spam: BTreeMap<u32, (Header, u64)>,
    trash: BTreeMap<u32, (Header, u64)>,
    drafts: BTreeMap<u32, String>,
    /// What's in Sent, by its Message-ID.
    sent: Vec<String>,
    uidvalidity: u32,
    uidnext: u32,
    modseq: u64,
    /// Calls left before the connection drops.
    calls_left: Option<u32>,
    refuses: Option<ImapError>,
    /// How often something was done, to however many.
    commands: u32,
    /// Messages Google can't give, by number.
    broken: Vec<u32>,
    /// Every header given, and body asked for.
    headers_given: Vec<u32>,
    bodies_asked: Vec<u32>,
    applied: Vec<(u32, Action)>,
    /// Happens at Google right after the next headers are given.
    meanwhile: Option<Box<dyn FnOnce(&mut Gmail)>>,
}

impl Gmail {
    fn with(count: u32) -> Self {
        let mut gmail = Self { uidvalidity: 1, uidnext: 1, ..Default::default() };
        (0..count).for_each(|_| gmail.arrive());
        gmail
    }

    fn arrive(&mut self) {
        let uid = self.uidnext;
        self.uidnext += 1;
        self.modseq += 1;
        let header = Header {
            msgid: uid.into(),
            thrid: uid.into(),
            uid,
            date: uid.into(),
            size: 100,
            subject: format!("{uid}"),
            labels: vec!["\\Inbox".into()],
            ..Default::default()
        };
        self.mail.insert(uid, (header, self.modseq));
    }

    fn of(&mut self, folder: Folder) -> &mut BTreeMap<u32, (Header, u64)> {
        match folder {
            Folder::AllMail => &mut self.mail,
            Folder::Spam => &mut self.spam,
            Folder::Trash => &mut self.trash,
        }
    }

    /// As Gmail does: with another number in another folder.
    fn shift(&mut self, uid: u32, from: Folder, to: Folder) {
        if let Some((mut header, _)) = self.of(from).remove(&uid) {
            self.modseq += 1;
            header.uid = self.uidnext;
            self.uidnext += 1;
            if to == Folder::AllMail {
                header.labels = vec!["\\Inbox".into()];
            }
            let entry = (header.clone(), self.modseq);
            self.of(to).insert(header.uid, entry);
        }
    }

    fn change(&mut self, uid: u32, how: impl FnOnce(&mut Header)) {
        self.modseq += 1;
        let (header, modseq) = self.mail.get_mut(&uid).unwrap();
        how(header);
        *modseq = self.modseq;
    }

    fn call(&mut self) -> wayemail_imap::Result<()> {
        match &mut self.calls_left {
            Some(0) => Err(ImapError::Disconnected),
            Some(left) => {
                *left -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }
}

impl Mailbox for Gmail {
    fn open(&mut self, folder: Folder) -> wayemail_imap::Result<Option<Selected>> {
        self.call()?;
        let exists = self.of(folder).len() as u32;
        Ok(Some(Selected { uidvalidity: self.uidvalidity, uidnext: self.uidnext, exists, modseq: self.modseq }))
    }

    fn headers(&mut self, folder: Folder, from: u32, to: u32) -> wayemail_imap::Result<Vec<Header>> {
        self.call()?;
        assert!(from <= to, "{from}:{to}");
        if folder == Folder::AllMail && self.broken.iter().any(|uid| (from..=to).contains(uid)) {
            return Err(ImapError::Refused("Some messages could not be FETCHed (Failure)".into()));
        }
        let found: Vec<Header> = self.of(folder).range(from..=to).map(|(_, (header, _))| header.clone()).collect();
        self.headers_given.extend(found.iter().map(|header| header.uid));
        if let Some(meanwhile) = self.meanwhile.take() {
            meanwhile(self);
        }
        Ok(found)
    }

    fn body(&mut self, folder: Folder, uid: u32) -> wayemail_imap::Result<Option<Vec<u8>>> {
        self.call()?;
        self.bodies_asked.push(uid);
        if self.broken.contains(&uid) {
            return Err(ImapError::Refused("Some messages could not be FETCHed (Failure)".into()));
        }
        Ok(self.of(folder).contains_key(&uid).then(|| format!("Subject: {uid}\r\n\r\nbody {uid}").into_bytes()))
    }

    fn changed_since(&mut self, folder: Folder, modseq: u64) -> wayemail_imap::Result<Vec<Changed>> {
        self.call()?;
        let changed = self.of(folder).values().filter(|(_, at)| *at > modseq);
        Ok(changed
            .map(|(header, _)| Changed {
                uid: header.uid,
                seen: header.seen,
                starred: header.starred,
                labels: header.labels.clone(),
            })
            .collect())
    }

    fn all_uids(&mut self, folder: Folder) -> wayemail_imap::Result<Vec<u32>> {
        self.call()?;
        Ok(self.of(folder).keys().copied().collect())
    }

    fn apply(&mut self, folder: Folder, uids: &[u32], action: &Action) -> wayemail_imap::Result<()> {
        self.call()?;
        if let Some(error) = &self.refuses {
            return Err(error.clone());
        }
        if uids.iter().any(|uid| self.broken.contains(uid)) {
            return Err(ImapError::Refused("no".into()));
        }
        self.commands += 1;
        for &uid in uids {
        self.applied.push((uid, action.clone()));
        match action.clone() {
            Action::Archive => self.change(uid, |header| header.labels.clear()),
            Action::Star(on) => self.change(uid, |header| header.starred = on),
            Action::Read(on) => self.change(uid, |header| header.seen = on),
            Action::Label(label, _) => self.change(uid, |header| header.labels.push(label)),
            Action::Inbox if folder == Folder::AllMail => self.change(uid, |header| header.labels.push("\\Inbox".into())),
            Action::Inbox => self.shift(uid, folder, Folder::AllMail),
            Action::Delete => self.shift(uid, folder, Folder::Trash),
            Action::Spam => self.shift(uid, folder, Folder::Spam),
        }
        }
        Ok(())
    }

    fn put_draft(&mut self, raw: &[u8], before: Option<(u32, u32)>) -> wayemail_imap::Result<Option<(u32, u32)>> {
        self.call()?;
        if let Some((_, before)) = before {
            self.drafts.remove(&before);
        }
        let uid = self.uidnext;
        self.uidnext += 1;
        self.drafts.insert(uid, String::from_utf8_lossy(raw).into_owned());
        Ok(Some((1, uid)))
    }

    fn search(&mut self, folder: Folder, words: &str) -> wayemail_imap::Result<Vec<u32>> {
        self.call()?;
        if let Some(id) = words.strip_prefix("in:sent rfc822msgid:") {
            return Ok(if self.sent.iter().any(|sent| sent == id) { vec![1] } else { vec![] });
        }
        Ok(self.of(folder).values().filter(|(header, _)| header.subject.contains(words)).map(|(header, _)| header.uid).collect())
    }

    fn remove_draft(&mut self, (_, uid): (u32, u32)) -> wayemail_imap::Result<()> {
        self.call()?;
        self.drafts.remove(&uid);
        Ok(())
    }
}

/// Sends nothing.
struct Nobody;

impl Post for Nobody {
    fn send(&mut self, _: &Outgoing) -> Result<(), SendError> {
        Err(SendError::Later("offline".into()))
    }
}

fn store() -> (tempfile::TempDir, Store) {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&file(folder.path())).unwrap();
    (folder, store)
}

fn file(folder: &Path) -> std::path::PathBuf {
    folder.join("mail.db")
}

fn sync(gmail: &mut Gmail, store: &mut Store) -> Result<(), SyncError> {
    pass(gmail, store, Folder::AllMail, &mut || Ok(vec![]), &|_| ())
}

fn all(store: &Store, view: &View) -> Vec<u64> {
    store.thread_ids(view, Sort::default()).unwrap()
}

// ---- Passes

#[test]
fn first_sync_brings_everything() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(1203), store());
    let events = RefCell::new(Vec::new());
    pass(&mut gmail, &mut store, Folder::AllMail, &mut || Ok(vec![]), &|event| events.borrow_mut().push(event)).unwrap();
    assert_eq!(all(&store, &View::Inbox).len(), 1203);
    // The newest come first.
    assert_eq!(gmail.headers_given.iter().take(500).max(), Some(&1203));
    let events = events.into_inner();
    assert!(events.contains(&Event::Progress { done: 500, total: 1203 }), "{events:?}");
    assert!(events.contains(&Event::Changed));
    assert_eq!(store.state(Folder::AllMail).unwrap().unwrap().backfilled_to, None);
}

#[test]
fn an_empty_account_syncs() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(0), store());
    sync(&mut gmail, &mut store).unwrap();
    gmail.arrive();
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(all(&store, &View::Inbox), [1]);
}

#[test]
fn a_dropped_first_sync_resumes() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(2600), store());
    let mut tries = 0;
    loop {
        gmail.calls_left = Some(4);
        tries += 1;
        match sync(&mut gmail, &mut store) {
            Ok(()) => break,
            Err(error) => assert_eq!(error, SyncError::Offline),
        }
        assert!(tries < 20);
    }
    assert!(tries > 1);
    // Everything once, and nothing twice.
    gmail.headers_given.sort_unstable();
    assert_eq!(gmail.headers_given, (1..=2600).collect::<Vec<_>>());
    assert_eq!(all(&store, &View::Inbox).len(), 2600);
}

#[test]
fn new_mail_arrives_and_only_it() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(3), store());
    sync(&mut gmail, &mut store).unwrap();
    gmail.headers_given.clear();
    sync(&mut gmail, &mut store).unwrap();
    assert!(gmail.headers_given.is_empty());
    gmail.arrive();
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(gmail.headers_given, [4]);
    assert_eq!(all(&store, &View::Inbox), [4, 3, 2, 1]);
}

#[test]
fn changes_elsewhere_come_here() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(3), store());
    sync(&mut gmail, &mut store).unwrap();
    gmail.change(2, |header| {
        header.seen = true;
        header.labels = vec!["Travel".into()];
    });
    gmail.mail.remove(&3);
    gmail.arrive();
    sync(&mut gmail, &mut store).unwrap();
    assert!(store.messages(Folder::AllMail, 2).unwrap()[0].seen);
    assert_eq!(all(&store, &View::Label("Travel".into())), [2]);
    assert_eq!(all(&store, &View::AllMail), [4, 2, 1]);
}

#[test]
fn a_change_during_the_pass_is_caught_next_time() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(3), store());
    gmail.meanwhile = Some(Box::new(|gmail| {
        gmail.change(3, |header| header.starred = true);
        gmail.arrive();
    }));
    sync(&mut gmail, &mut store).unwrap();
    assert!(all(&store, &View::Starred).is_empty());
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(all(&store, &View::Starred), [3]);
    assert_eq!(all(&store, &View::Inbox).len(), 4);
}

/// The window has a connection of its own, and stars a message between two batches.
#[test]
fn a_star_made_while_syncing_stays_and_is_sent() {
    let (mut gmail, (folder, mut store)) = (Gmail::with(1200), store());
    let mut window = Store::open(&file(folder.path())).unwrap();
    let mut starred = false;
    let mut urgent = || {
        if !starred && !window.messages(Folder::AllMail, 1200).unwrap().is_empty() {
            window.act(&[(1200, Action::Star(true))], 0).unwrap();
            starred = true;
        }
        Ok(vec![])
    };
    pass(&mut gmail, &mut store, Folder::AllMail, &mut urgent, &|_| ()).unwrap();
    assert_eq!(gmail.applied, [(1200, Action::Star(true))]);
    assert_eq!(all(&store, &View::Starred), [1200]);
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(all(&store, &View::Starred), [1200]);
}

#[test]
fn a_refused_action_is_undone() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(1), store());
    sync(&mut gmail, &mut store).unwrap();
    store.act(&[(1, Action::Archive)], 0).unwrap();
    gmail.refuses = Some(ImapError::Refused("no".into()));
    let events = RefCell::new(Vec::new());
    pass(&mut gmail, &mut store, Folder::AllMail, &mut || Ok(vec![]), &|event| events.borrow_mut().push(event)).unwrap();
    assert!(events.borrow().contains(&Event::ActionRefused { msgid: 1, why: "no".into() }));
    assert_eq!(all(&store, &View::Inbox), [1]);
    assert!(store.queued(0).unwrap().is_empty());
}

#[test]
fn offline_actions_are_sent_later_in_order() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(2), store());
    sync(&mut gmail, &mut store).unwrap();
    store.act(&[(1, Action::Star(true))], 0).unwrap();
    store.act(&[(2, Action::Delete)], 0).unwrap();
    store.act(&[(1, Action::Star(false))], 0).unwrap();
    // Drops after the first is sent.
    gmail.calls_left = Some(2);
    assert_eq!(sync(&mut gmail, &mut store), Err(SyncError::Offline));
    assert_eq!(store.queued(0).unwrap().len(), 2);
    assert_eq!(all(&store, &View::AllMail), [1]);
    gmail.calls_left = None;
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(
        gmail.applied,
        [(1, Action::Star(true)), (2, Action::Delete), (1, Action::Star(false))]
    );
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(all(&store, &View::AllMail), [1]);
    assert_eq!(store.uids(Folder::AllMail).unwrap(), [1]);
}

#[test]
fn new_uidvalidity_keeps_bodies_and_actions() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(3), store());
    sync(&mut gmail, &mut store).unwrap();
    store.put_body(2, b"kept", "kept", "", "").unwrap();
    store.act(&[(2, Action::Star(true))], 0).unwrap();
    // Google numbers what's left again, 1 is gone.
    let mail = std::mem::take(&mut gmail.mail);
    gmail.uidvalidity = 2;
    for (uid, (mut header, modseq)) in mail.into_iter().skip(1) {
        header.uid = uid + 10;
        gmail.mail.insert(uid + 10, (header, modseq));
    }
    gmail.uidnext = 14;
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(store.uids(Folder::AllMail).unwrap(), [12, 13]);
    assert_eq!(all(&store, &View::AllMail), [3, 2]);
    assert_eq!(store.body(2).unwrap().unwrap(), b"kept");
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(gmail.applied, [(12, Action::Star(true))]);
}

#[test]
fn bodies_come_newest_first_until_there_are_no_more() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(5), store());
    sync(&mut gmail, &mut store).unwrap();
    assert!(bodies(&mut gmail, &mut store, 2, 3, &|_| ()).unwrap());
    assert_eq!(gmail.bodies_asked, [5, 4, 3]);
    // Gone since: not asked for forever.
    gmail.mail.remove(&2);
    assert!(!bodies(&mut gmail, &mut store, 2, 3, &|_| ()).unwrap());
    assert!(!bodies(&mut gmail, &mut store, 2, 3, &|_| ()).unwrap());
    assert_eq!(gmail.bodies_asked, [5, 4, 3, 2]);
    assert_eq!(store.rows(Folder::AllMail, &[5]).unwrap()[0].snippet, "body 5");
}

#[test]
fn an_opened_message_comes_at_once() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(5), store());
    sync(&mut gmail, &mut store).unwrap();
    attend(&mut gmail, &mut store, &[1, 1, 99], &|_| ()).unwrap();
    assert_eq!(gmail.bodies_asked, [1]);
    assert!(store.body(1).unwrap().is_some());
}

#[test]
fn deleted_mail_is_in_the_trash_and_can_come_back() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(3), store());
    let everything = |gmail: &mut Gmail, store: &mut Store| {
        for folder in Folder::ALL {
            pass(gmail, store, folder, &mut || Ok(vec![]), &|_| ()).unwrap();
        }
    };
    everything(&mut gmail, &mut store);
    store.put_body(2, b"kept", "", "", "").unwrap();
    store.act(&[(2, Action::Delete)], 0).unwrap();
    everything(&mut gmail, &mut store);
    assert_eq!((all(&store, &View::Trash), all(&store, &View::AllMail)), (vec![2], vec![3, 1]));
    assert_eq!(store.place_of(2).unwrap(), Some((Folder::Trash, 4)));
    store.act(&[(2, Action::Inbox)], 0).unwrap();
    everything(&mut gmail, &mut store);
    everything(&mut gmail, &mut store);
    assert_eq!((all(&store, &View::Trash), all(&store, &View::Inbox)), (vec![], vec![3, 2, 1]));
    assert_eq!(store.body(2).unwrap().unwrap(), b"kept");
    // The Trash emptied elsewhere, before its new number was heard of here.
    store.act(&[(1, Action::Delete)], 0).unwrap();
    everything(&mut gmail, &mut store);
    gmail.trash.clear();
    everything(&mut gmail, &mut store);
    assert!(all(&store, &View::Trash).is_empty());
}

#[test]
fn new_mail_is_told_of_but_not_the_first_sync() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(3), store());
    let new = RefCell::new(Vec::new());
    let tell = |event| {
        if let Event::NewMail(mail) = event {
            new.borrow_mut().extend(mail.into_iter().map(|header| header.uid));
        }
    };
    pass(&mut gmail, &mut store, Folder::AllMail, &mut || Ok(vec![]), &tell).unwrap();
    assert!(new.borrow().is_empty());
    (0..3).for_each(|_| gmail.arrive());
    // Read on a phone already, and one that skipped the inbox.
    gmail.change(5, |header| header.seen = true);
    gmail.change(6, |header| header.labels.clear());
    pass(&mut gmail, &mut store, Folder::AllMail, &mut || Ok(vec![]), &tell).unwrap();
    assert_eq!(new.into_inner(), [4]);
}

#[test]
fn many_go_as_one_and_one_refused_doesnt_take_the_others_with_it() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(450), store());
    sync(&mut gmail, &mut store).unwrap();
    let read: Vec<_> = (1..=450).map(|msgid| (msgid, Action::Read(true))).collect();
    store.act(&read, 0).unwrap();
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!((gmail.commands, gmail.applied.len()), (3, 450));
    assert_eq!(store.unread(&View::Inbox).unwrap(), 0);
    gmail.broken = vec![7];
    store.act(&(1..=20).map(|msgid| (msgid, Action::Archive)).collect::<Vec<_>>(), 0).unwrap();
    attend(&mut gmail, &mut store, &[], &|_| ()).unwrap();
    assert!(store.queued(0).unwrap().is_empty());
    let left = all(&store, &View::Inbox);
    assert!(left.contains(&7) && !left.contains(&6) && !left.contains(&8));
}

/// Nothing is sent before it's due, and then without anyone asking.
#[test]
fn what_can_be_undone_waits() {
    let (_folder, mut store) = store();
    let gmail = Rc::new(RefCell::new(Gmail::with(1)));
    let (commands, orders) = mpsc::channel();
    sync(&mut gmail.borrow_mut(), &mut store).unwrap();
    store.act(&[(1, Action::Archive)], now() + 2).unwrap();
    let began = std::time::Instant::now();
    let watching = gmail.clone();
    let mut connect = || Ok(Box::new(Shared(gmail.clone())) as Box<dyn Mailbox>);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(3500));
        commands.send(Command::Stop).ok();
    });
    run(&mut connect, &mut Nobody, "me@gmail.com", &mut store, &orders, &AtomicBool::new(true), &|_| {
        if began.elapsed() < Duration::from_millis(900)
            && let Ok(gmail) = watching.try_borrow()
        {
            assert!(gmail.applied.is_empty());
        }
    });
    assert_eq!(watching.borrow().applied, [(1, Action::Archive)]);
}

// ---- Sending

struct Posted(Vec<i64>, Result<(), SendError>);

impl Post for Posted {
    fn send(&mut self, message: &Outgoing) -> Result<(), SendError> {
        self.0.push(message.id);
        self.1.clone()
    }
}

fn written(store: &mut Store, due: i64, message_id: &str) -> i64 {
    store.send(b"x", "me@x.y", &["a@x.y".into()], due, "written", message_id).unwrap()
}

#[test]
fn messages_are_sent_once_and_when_due() {
    let (_folder, mut store) = store();
    written(&mut store, now() + 100, "later@x");
    let first = written(&mut store, now(), "now@x");
    let mut post = Posted(vec![], Ok(()));
    let events = RefCell::new(Vec::new());
    for _ in 0..2 {
        outbox::send(&mut post, &mut Gmail::with(0), &mut store, &|event| events.borrow_mut().push(event)).unwrap();
    }
    assert_eq!(post.0, [first]);
    assert_eq!(events.into_inner(), [Event::Sent]);
    assert_eq!(store.outbox().unwrap().len(), 1);
}

#[test]
fn what_cant_be_sent_waits_and_is_told_of() {
    let (_folder, mut store) = store();
    let message = written(&mut store, 0, "1@x");
    let events = RefCell::new(Vec::new());
    let tell = |event| events.borrow_mut().push(event);
    let gmail = &mut Gmail::with(0);
    // Offline: tried again soon, and nobody's bothered with it.
    outbox::send(&mut Posted(vec![], Err(SendError::Later("busy".into()))), gmail, &mut store, &tell).unwrap();
    assert_eq!((store.hand_over(now()).unwrap(), store.outbox().unwrap()[0].problem.as_str()), (None, "busy"));
    assert!(store.next_outgoing(now()).unwrap().unwrap() <= now() + 60);
    store.send_now(message, 0).unwrap();
    outbox::send(&mut Posted(vec![], Err(SendError::Never("no such user".into()))), gmail, &mut store, &tell).unwrap();
    assert_eq!(events.into_inner(), [Event::Changed, Event::NotSent { id: message, why: "no such user".into() }]);
    // Not tried again by itself, and still there to be mended.
    assert_eq!(store.hand_over(now() + 86_400 * 365).unwrap(), None);
    assert_eq!(store.call_back(message, 0).unwrap().unwrap().0, "written");
}

/// Lost right after the message was handed over, or Wayemail ended there: it's never sent again by
/// itself.
#[test]
fn a_message_that_may_be_sent_isnt_sent_again() {
    let (_folder, mut store) = store();
    let (arrived, lost) = (written(&mut store, 0, "arrived@x"), written(&mut store, 1, "lost@x"));
    let mut gmail = Gmail::with(0);
    gmail.sent.push("arrived@x".into());
    let events = RefCell::new(Vec::new());
    let tell = |event| events.borrow_mut().push(event);
    let mut post = Posted(vec![], Err(SendError::Unclear));
    // As if both were being sent when it ended, a while ago.
    for _ in 0..2 {
        store.hand_over(10).unwrap().unwrap();
    }
    for _ in 0..3 {
        outbox::send(&mut post, &mut gmail, &mut store, &tell).unwrap();
    }
    assert!(post.0.is_empty());
    let left = store.outbox().unwrap();
    assert_eq!(left.iter().map(|message| (message.id, message.stands)).collect::<Vec<_>>(), [(lost, Stands::Stuck)]);
    let events = events.into_inner();
    assert!(matches!(&events[..], [Event::Sent, Event::NotSent { id, .. }] if *id == lost), "{events:?} {arrived}");
    // Just now: it's looked for a while before anyone's bothered.
    let new = written(&mut store, 0, "new@x");
    outbox::send(&mut post, &mut gmail, &mut store, &|_| ()).unwrap();
    outbox::send(&mut post, &mut gmail, &mut store, &|_| ()).unwrap();
    assert_eq!(post.0, [new]);
    assert_eq!(store.outbox().unwrap().iter().find(|message| message.id == new).unwrap().stands, Stands::HandedOver);
}

#[test]
fn an_answer_ends_a_snooze() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(2), store());
    sync(&mut gmail, &mut store).unwrap();
    let thread = store.thread_ids(&View::Inbox, Default::default()).unwrap()[0];
    store.snooze(thread, Some(now() + 1000)).unwrap();
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(store.thread_ids(&View::Snoozed, Default::default()).unwrap(), [thread]);
    gmail.arrive();
    gmail.mail.values_mut().next_back().unwrap().0.thrid = thread;
    sync(&mut gmail, &mut store).unwrap();
    assert!(store.thread_ids(&View::Snoozed, Default::default()).unwrap().is_empty());
    assert_eq!(store.thread_ids(&View::Inbox, Default::default()).unwrap()[0], thread);
}

#[test]
fn drafts_have_one_copy_at_gmail() {
    let (_folder, mut store) = store();
    let mut gmail = Gmail::with(0);
    let draft = |subject: &str| Composed {
        from: Person { name: String::new(), address: "me@x.y".into() },
        subject: subject.into(),
        message_id: "1@x.y".into(),
        ..Default::default()
    };
    let id = store.put_draft(None, &draft("one").to_content(), now() - 60).unwrap();
    outbox::drafts(&mut gmail, &mut store, &|_| ()).unwrap();
    store.put_draft(Some(id), &draft("two").to_content(), now() - 30).unwrap();
    outbox::drafts(&mut gmail, &mut store, &|_| ()).unwrap();
    outbox::drafts(&mut gmail, &mut store, &|_| ()).unwrap();
    assert_eq!(gmail.drafts.len(), 1);
    assert!(gmail.drafts.values().next().unwrap().contains("Subject: two"));
    // Still being typed: not yet.
    store.put_draft(Some(id), &draft("three").to_content(), now()).unwrap();
    outbox::drafts(&mut gmail, &mut store, &|_| ()).unwrap();
    assert!(gmail.drafts.values().next().unwrap().contains("Subject: two"));
}

// ---- What Google won't give or do

#[test]
fn one_broken_message_doesnt_stop_the_rest() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(1200), store());
    gmail.broken = vec![300, 900];
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(all(&store, &View::Inbox).len(), 1198);
    gmail.arrive();
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(all(&store, &View::Inbox)[0], 1201);
    // Mended at Google: it comes after all.
    gmail.broken.clear();
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(all(&store, &View::Inbox).len(), 1201);
}

/// Refusing everything is another matter: that isn't an account without mail.
#[test]
fn refusing_everything_is_a_problem() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(600), store());
    gmail.broken = (1..=600).collect();
    assert!(matches!(sync(&mut gmail, &mut store), Err(SyncError::Problem(_))));
    assert_eq!(store.state(Folder::AllMail).unwrap().unwrap().backfilled_to, Some(601));
}

#[test]
fn a_broken_body_doesnt_stop_the_others() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(3), store());
    sync(&mut gmail, &mut store).unwrap();
    gmail.broken = vec![3];
    attend(&mut gmail, &mut store, &[3], &|_| ()).unwrap();
    assert!(store.lacks_body(3).unwrap());
    assert!(!bodies(&mut gmail, &mut store, 0, 10, &|_| ()).unwrap());
    assert_eq!(gmail.bodies_asked, [3, 2, 1]);
    assert_eq!(store.body(3).unwrap(), None);
    // Asked for again by hand, it's tried again.
    gmail.broken.clear();
    attend(&mut gmail, &mut store, &[3], &|_| ()).unwrap();
    assert!(!store.lacks_body(3).unwrap() && store.body(3).unwrap().is_some());
}

/// Deleted here before its body came, then taken back out of the Trash on a phone.
#[test]
fn a_message_that_comes_back_has_its_text() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(1), store());
    sync(&mut gmail, &mut store).unwrap();
    let mut back = gmail.mail.remove(&1).unwrap();
    bodies(&mut gmail, &mut store, 0, 10, &|_| ()).unwrap();
    assert_eq!(store.body(1).unwrap(), None);
    back.0.uid = 2;
    gmail.modseq += 1;
    gmail.uidnext = 3;
    gmail.mail.insert(2, back);
    sync(&mut gmail, &mut store).unwrap();
    bodies(&mut gmail, &mut store, 0, 10, &|_| ()).unwrap();
    assert!(store.body(1).unwrap().is_some());
}

#[test]
fn actions_wait_while_google_is_busy() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(2), store());
    sync(&mut gmail, &mut store).unwrap();
    store.act(&[(1, Action::Archive)], 0).unwrap();
    for error in [ImapError::Busy("[UNAVAILABLE] Later".into()), ImapError::Protocol("?".into())] {
        gmail.refuses = Some(error);
        gmail.arrive();
        // New mail still comes meanwhile.
        sync(&mut gmail, &mut store).unwrap();
        assert_eq!(store.queued(0).unwrap().len(), 1);
        assert!(!all(&store, &View::Inbox).contains(&1));
    }
    assert_eq!(all(&store, &View::Inbox), [4, 3, 2]);
    gmail.refuses = None;
    sync(&mut gmail, &mut store).unwrap();
    assert_eq!(gmail.applied, [(1, Action::Archive)]);
}

// ---- The worker

/// A connection to a Gmail that's shared, as the worker owns what it connects to.
struct Shared(Rc<RefCell<Gmail>>);

impl Mailbox for Shared {
    fn open(&mut self, folder: Folder) -> wayemail_imap::Result<Option<Selected>> {
        self.0.borrow_mut().open(folder)
    }
    fn headers(&mut self, folder: Folder, from: u32, to: u32) -> wayemail_imap::Result<Vec<Header>> {
        self.0.borrow_mut().headers(folder, from, to)
    }
    fn body(&mut self, folder: Folder, uid: u32) -> wayemail_imap::Result<Option<Vec<u8>>> {
        self.0.borrow_mut().body(folder, uid)
    }
    fn changed_since(&mut self, folder: Folder, modseq: u64) -> wayemail_imap::Result<Vec<Changed>> {
        self.0.borrow_mut().changed_since(folder, modseq)
    }
    fn all_uids(&mut self, folder: Folder) -> wayemail_imap::Result<Vec<u32>> {
        self.0.borrow_mut().all_uids(folder)
    }
    fn apply(&mut self, folder: Folder, uids: &[u32], action: &Action) -> wayemail_imap::Result<()> {
        self.0.borrow_mut().apply(folder, uids, action)
    }
    fn put_draft(&mut self, raw: &[u8], before: Option<(u32, u32)>) -> wayemail_imap::Result<Option<(u32, u32)>> {
        self.0.borrow_mut().put_draft(raw, before)
    }
    fn search(&mut self, folder: Folder, words: &str) -> wayemail_imap::Result<Vec<u32>> {
        self.0.borrow_mut().search(folder, words)
    }
    fn remove_draft(&mut self, copy: (u32, u32)) -> wayemail_imap::Result<()> {
        self.0.borrow_mut().remove_draft(copy)
    }
}

#[test]
fn waits_grow_to_five_minutes() {
    let seconds: Vec<u64> = (1..=5).map(|failures| backoff(failures).as_secs()).collect();
    assert_eq!(seconds, [1, 2, 4, 8, 16]);
    assert_eq!(backoff(12), Duration::from_secs(300));
    assert_eq!(backoff(u32::MAX), Duration::from_secs(300));
}

#[test]
fn revoked_asks_to_sign_in_and_stops() {
    let (_folder, mut store) = store();
    let (_commands, orders) = mpsc::channel();
    let (tries, events) = (RefCell::new(0), RefCell::new(Vec::new()));
    let mut connect = || {
        *tries.borrow_mut() += 1;
        Err(SyncError::SignInAgain)
    };
    run(&mut connect, &mut Nobody, "me@gmail.com", &mut store, &orders, &AtomicBool::new(false), &|event| events.borrow_mut().push(event));
    assert_eq!(*tries.borrow(), 1);
    assert_eq!(events.into_inner(), [Event::SignInAgain]);
}

#[test]
fn comes_back_after_being_offline() {
    let (_folder, mut store) = store();
    let gmail = Rc::new(RefCell::new(Gmail::with(3)));
    // Recent enough for their bodies to be kept.
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs().cast_signed();
    gmail.borrow_mut().mail.values_mut().for_each(|(header, _)| header.date = now);
    let (commands, orders) = mpsc::channel();
    let (tries, events) = (RefCell::new(0), RefCell::new(Vec::new()));
    let mut connect = || {
        *tries.borrow_mut() += 1;
        if *tries.borrow() == 1 {
            // Asking for a sync tries again without waiting.
            commands.send(Command::SyncNow).unwrap();
            return Err(SyncError::Offline);
        }
        Ok(Box::new(Shared(gmail.clone())) as Box<dyn Mailbox>)
    };
    let began = std::time::Instant::now();
    run(&mut connect, &mut Nobody, "me@gmail.com", &mut store, &orders, &AtomicBool::new(false), &|event| {
        // Stops once the bodies are here.
        if event == Event::Changed && gmail.try_borrow().is_ok_and(|gmail| gmail.bodies_asked.len() == 3) {
            commands.send(Command::Stop).ok();
        }
        events.borrow_mut().push(event);
    });
    assert!(began.elapsed() < Duration::from_millis(900));
    let events = events.into_inner();
    let at = |event: Event| events.iter().position(|other| *other == event);
    assert_eq!(at(Event::Offline), Some(0));
    assert!(at(Event::UpToDate) > at(Event::Offline), "{events:?}");
    assert_eq!(all(&store, &View::Inbox).len(), 3);
}

#[test]
fn without_a_keyring_it_stops_asking() {
    let (_folder, mut store) = store();
    let (_commands, orders) = mpsc::channel();
    let events = RefCell::new(Vec::new());
    run(&mut || Err(SyncError::NoKeyring), &mut Nobody, "me@gmail.com", &mut store, &orders, &AtomicBool::new(false), &|event| events.borrow_mut().push(event));
    assert_eq!(events.into_inner(), [Event::NoKeyring]);
}

/// A connection that drops at the same body each time isn't tried again every second.
#[test]
fn waits_grow_when_only_bodies_fail() {
    let (_folder, mut store) = store();
    let gmail = Rc::new(RefCell::new(Gmail::with(1)));
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs().cast_signed();
    gmail.borrow_mut().mail.values_mut().for_each(|(header, _)| header.date = now);
    let (commands, orders) = mpsc::channel();
    let tries = RefCell::new(Vec::new());
    let mut connect = || {
        tries.borrow_mut().push(std::time::Instant::now());
        if tries.borrow().len() == 3 {
            commands.send(Command::Stop).unwrap();
        }
        // Enough calls for the pass (the first has the backfill), none for the body.
        gmail.borrow_mut().calls_left = Some(if tries.borrow().len() == 1 { 6 } else { 3 });
        Ok(Box::new(Shared(gmail.clone())) as Box<dyn Mailbox>)
    };
    run(&mut connect, &mut Nobody, "me@gmail.com", &mut store, &orders, &AtomicBool::new(false), &|_| ());
    let tries = tries.into_inner();
    assert!(tries[2] - tries[1] >= Duration::from_secs(2), "{:?}", tries[2] - tries[1]);
}

/// The window closed: its worker ends with it.
#[test]
fn ends_when_nobody_can_ask() {
    let (_folder, mut store) = store();
    let gmail = Rc::new(RefCell::new(Gmail::with(0)));
    let (commands, orders) = mpsc::channel();
    drop(commands);
    run(&mut || Ok(Box::new(Shared(gmail.clone())) as Box<dyn Mailbox>), &mut Nobody, "me@gmail.com", &mut store, &orders, &AtomicBool::new(false), &|_| ());
}

// ---- Messages someone is waiting to read

fn asked_for(ids: &[u64]) -> mpsc::Receiver<u64> {
    let (ask, asked) = mpsc::channel();
    ids.iter().for_each(|msgid| ask.send(*msgid).unwrap());
    asked
}

/// While the sync is still at its headers, what's opened comes by another way.
#[test]
fn an_opened_message_doesnt_wait_for_the_sync() {
    let (_folder, mut store) = store();
    let gmail = Rc::new(RefCell::new(Gmail::with(3)));
    sync(&mut gmail.borrow_mut(), &mut store).unwrap();
    let ((later, orders), told) = (mpsc::channel(), RefCell::new(Vec::new()));
    let mut connections = 0;
    let mut connect = || {
        connections += 1;
        Ok(Box::new(Shared(gmail.clone())) as Box<dyn Mailbox>)
    };
    fetch_asked(&mut connect, &mut store, &asked_for(&[1, 2, 3]), &later, &|event| told.borrow_mut().push(event));
    assert!((1..=3).all(|msgid| store.body(msgid).unwrap().is_some()));
    // The last one asked for is the one being looked at.
    assert_eq!(gmail.borrow().bodies_asked, [3, 2, 1]);
    assert_eq!(connections, 1);
    assert_eq!(told.into_inner(), [Event::Changed, Event::Changed, Event::Changed]);
    assert!(orders.try_recv().is_err());
}

/// What it can't get is left to the sync, which knows how to wait and what to say.
#[test]
fn what_cant_be_got_at_once_is_left_to_the_sync() {
    let left = |orders: &mpsc::Receiver<Command>| -> Vec<u64> {
        orders.try_iter().map(|order| if let Command::Fetch(msgid) = order { msgid } else { panic!() }).collect()
    };
    let (_folder, mut store) = store();
    let gmail = Rc::new(RefCell::new(Gmail::with(2)));
    sync(&mut gmail.borrow_mut(), &mut store).unwrap();
    let (later, orders) = mpsc::channel();
    fetch_asked(&mut || Err(SyncError::Offline), &mut store, &asked_for(&[1]), &later, &|_| ());
    assert_eq!(left(&orders), [1]);

    // Its number there may be another message's by now.
    gmail.borrow_mut().uidvalidity = 2;
    let mut connect = || Ok(Box::new(Shared(gmail.clone())) as Box<dyn Mailbox>);
    fetch_asked(&mut connect, &mut store, &asked_for(&[1]), &later, &|_| ());
    assert_eq!(left(&orders), [1]);
    assert!(gmail.borrow().bodies_asked.is_empty() && store.body(1).unwrap().is_none());

    // Gone from where it was: moved, perhaps. Only the sync can tell.
    gmail.borrow_mut().uidvalidity = 1;
    gmail.borrow_mut().mail.remove(&2);
    fetch_asked(&mut connect, &mut store, &asked_for(&[2]), &later, &|_| ());
    assert_eq!(left(&orders), [2]);
    assert!(!store.lacks_body(2).unwrap());
}

/// A connection that was dropped since is made anew, without anyone noticing.
#[test]
fn a_dropped_connection_is_made_again() {
    let (_folder, mut store) = store();
    let gmail = Rc::new(RefCell::new(Gmail::with(2)));
    sync(&mut gmail.borrow_mut(), &mut store).unwrap();
    let (later, orders) = mpsc::channel();
    let mut connections = 0;
    let mut connect = || {
        connections += 1;
        // Enough for one message.
        gmail.borrow_mut().calls_left = Some(2);
        Ok(Box::new(Shared(gmail.clone())) as Box<dyn Mailbox>)
    };
    fetch_asked(&mut connect, &mut store, &asked_for(&[1, 2]), &later, &|_| ());
    assert!((1..=2).all(|msgid| store.body(msgid).unwrap().is_some()));
    assert_eq!(connections, 2);
    assert!(orders.try_recv().is_err());
}

/// Headers got once more, as after an update: how far that is, not how much mail there is.
#[test]
fn getting_headers_again_counts_from_the_start() {
    let (mut gmail, (_folder, mut store)) = (Gmail::with(1203), store());
    sync(&mut gmail, &mut store).unwrap();
    let state = store.state(Folder::AllMail).unwrap().unwrap();
    store.set_state(Folder::AllMail, &wayemail_store::SyncState { backfilled_to: Some(1204), ..state }).unwrap();
    let done = RefCell::new(Vec::new());
    pass(&mut gmail, &mut store, Folder::AllMail, &mut || Ok(vec![]), &|event| {
        if let Event::Progress { done: now, .. } = event {
            done.borrow_mut().push(now);
        }
    })
    .unwrap();
    assert_eq!(done.into_inner(), [500, 1000, 1203]);
}
