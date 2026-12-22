use super::*;

fn store() -> (tempfile::TempDir, Store) {
    let folder = tempfile::tempdir().unwrap();
    let store = Store::open(&folder.path().join("mail.db")).unwrap();
    (folder, store)
}

/// Message `n`, in a thread of its own, in the inbox and unread.
fn mail(n: u32) -> Header {
    Header {
        msgid: n.into(),
        thrid: n.into(),
        uid: n,
        subject: format!("Subject {n}"),
        from_name: format!("Sender {n}"),
        from_address: format!("{n}@example.com"),
        to: "Me".into(),
        date: i64::from(n) * 100,
        size: 1000,
        labels: vec!["\\Inbox".into()],
        ..Default::default()
    }
}

fn ids(store: &Store, view: &View) -> Vec<u64> {
    store.thread_ids(view, Sort::default()).unwrap()
}

#[test]
fn ids_above_i64_max_survive() {
    let (_folder, mut store) = store();
    let header = Header { msgid: u64::MAX, thrid: u64::MAX - 1, ..mail(1) };
    store.put_headers(std::slice::from_ref(&header)).unwrap();
    assert_eq!(ids(&store, &View::Inbox), [u64::MAX - 1]);
    assert_eq!(store.messages(u64::MAX - 1).unwrap(), [header]);
}

#[test]
fn putting_twice_keeps_one_and_its_body() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1)]).unwrap();
    store.put_body(1, b"hello", "hello").unwrap();
    store.put_headers(&[Header { seen: true, uid: 9, ..mail(1) }]).unwrap();
    assert_eq!(ids(&store, &View::Inbox), [1]);
    assert_eq!(store.uids().unwrap(), [9]);
    assert!(store.messages(1).unwrap()[0].seen);
    assert_eq!(store.body(1).unwrap().unwrap(), b"hello");
    assert_eq!(store.rows(&[1]).unwrap()[0].snippet, "hello");
}

#[test]
fn threads_are_newest_first() {
    let (_folder, mut store) = store();
    // 1 has the oldest message, and a new one.
    let reply = Header { thrid: 1, seen: true, starred: true, has_attachment: true, ..mail(4) };
    store.put_headers(&[mail(1), mail(2), mail(3), reply]).unwrap();
    store.put_body(4, b"x", "the newest text").unwrap();
    assert_eq!(ids(&store, &View::Inbox), [1, 3, 2]);
    let row = &store.rows(&[1]).unwrap()[0];
    assert_eq!(
        *row,
        ThreadRow {
            thrid: 1,
            subject: "Subject 1".into(),
            senders: "Sender 1, Sender 4".into(),
            snippet: "the newest text".into(),
            date: 400,
            unread: 1,
            count: 2,
            starred: true,
            has_attachment: true,
        }
    );
}

#[test]
fn rows_keep_the_order_asked_for() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1), mail(2), mail(3)]).unwrap();
    let rows = store.rows(&[2, 77, 3, 1]).unwrap();
    assert_eq!(rows.iter().map(|row| row.thrid).collect::<Vec<_>>(), [2, 3, 1]);
}

#[test]
fn threads_sort_by_column() {
    let (_folder, mut store) = store();
    let named = |n, name: &str, subject: &str| Header {
        from_name: name.into(),
        subject: subject.into(),
        ..mail(n)
    };
    store.put_headers(&[named(1, "bob", "C"), named(2, "Ann", "b"), named(3, "Cy", "A")]).unwrap();
    let sorted = |by, descending| store.thread_ids(&View::Inbox, Sort { by, descending }).unwrap();
    assert_eq!(sorted(Column::From, false), [2, 1, 3]);
    assert_eq!(sorted(Column::Subject, true), [1, 2, 3]);
    assert_eq!(sorted(Column::Date, false), [1, 2, 3]);
}

#[test]
fn a_thread_only_sent_shows_who_to() {
    let (_folder, mut store) = store();
    store.put_headers(&[Header { labels: vec!["\\Sent".into()], to: "Lina".into(), ..mail(1) }]).unwrap();
    assert_eq!(store.rows(&[1]).unwrap()[0].senders, "To: Lina");
    assert_eq!(ids(&store, &View::Sent), [1]);
}

#[test]
fn a_sender_without_a_name_shows_the_address() {
    let (_folder, mut store) = store();
    store.put_headers(&[Header { from_name: String::new(), ..mail(1) }]).unwrap();
    assert_eq!(store.rows(&[1]).unwrap()[0].senders, "1@example.com");
}

#[test]
fn labels_and_unread() {
    let (_folder, mut store) = store();
    let labeled = Header { labels: vec!["Clients/Invoices".into(), "\\Important".into()], ..mail(2) };
    let second = Header { thrid: 1, ..mail(3) };
    store.put_headers(&[mail(1), labeled, second]).unwrap();
    assert_eq!(store.labels().unwrap(), ["Clients/Invoices"]);
    assert_eq!(ids(&store, &View::Label("Clients/Invoices".into())), [2]);
    // Threads, not messages.
    assert_eq!(store.unread(&View::Inbox).unwrap(), 1);
    assert_eq!(store.unread(&View::AllMail).unwrap(), 2);
}

#[test]
fn unread_of_every_view_at_once() {
    let (_folder, mut store) = store();
    let labeled = Header { labels: vec!["Travel".into(), "\\Inbox".into()], thrid: 1, ..mail(2) };
    store.put_headers(&[mail(1), labeled, Header { seen: true, starred: true, ..mail(3) }]).unwrap();
    let unread = store.unread_by_view().unwrap();
    assert_eq!(unread.get(&View::Inbox), Some(&1));
    assert_eq!(unread.get(&View::AllMail), Some(&1));
    assert_eq!(unread.get(&View::Label("Travel".into())), Some(&1));
    assert_eq!(unread.get(&View::Starred), None);
}

#[test]
fn archiving_leaves_inbox_but_not_all_mail() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1)]).unwrap();
    store.act(1, Action::Archive).unwrap();
    assert!(ids(&store, &View::Inbox).is_empty());
    assert_eq!(ids(&store, &View::AllMail), [1]);
    assert_eq!(store.queued().unwrap()[0].action, Action::Archive);
}

#[test]
fn deleting_hides_everywhere() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1)]).unwrap();
    store.act(1, Action::Star(true)).unwrap();
    store.act(1, Action::Delete).unwrap();
    for view in [View::Inbox, View::AllMail, View::Starred] {
        assert!(ids(&store, &view).is_empty(), "{view:?}");
    }
    assert!(store.messages(1).unwrap().is_empty());
    assert_eq!(store.unread(&View::AllMail).unwrap(), 0);
}

/// One deleted message leaves the rest of its thread.
#[test]
fn a_deleted_message_leaves_its_thread() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1), Header { thrid: 1, ..mail(2) }]).unwrap();
    store.act(2, Action::Delete).unwrap();
    let row = &store.rows(&[1]).unwrap()[0];
    assert_eq!((row.count, row.date, row.senders.as_str()), (1, 100, "Sender 1"));
}

#[test]
fn queued_actions_win_over_what_google_says() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1)]).unwrap();
    store.act(1, Action::Star(true)).unwrap();
    store.act(1, Action::Archive).unwrap();
    let inbox = ["\\Inbox".to_owned(), "New".to_owned()];
    store.update_flags(1, true, false, &inbox).unwrap();
    let shown = &store.messages(1).unwrap()[0];
    assert!(shown.seen && shown.starred);
    assert_eq!(shown.labels, ["New"]);
    store.put_headers(&[mail(1)]).unwrap();
    assert_eq!(ids(&store, &View::Starred), [1]);
    assert!(ids(&store, &View::Inbox).is_empty());
}

#[test]
fn what_is_done_stays_until_google_says_otherwise() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1)]).unwrap();
    store.act(1, Action::Star(true)).unwrap();
    store.act(1, Action::Read(true)).unwrap();
    for queued in store.queued().unwrap() {
        store.done(queued.id).unwrap();
    }
    assert!(store.queued().unwrap().is_empty());
    let shown = &store.messages(1).unwrap()[0];
    assert!(shown.seen && shown.starred);
    store.update_flags(1, true, false, &["\\Inbox".into()]).unwrap();
    assert!(ids(&store, &View::Starred).is_empty());
}

#[test]
fn undo_goes_back_to_what_google_said() {
    let (_folder, mut store) = store();
    let before = mail(1);
    store.put_headers(std::slice::from_ref(&before)).unwrap();
    for action in [Action::Star(true), Action::Archive, Action::Delete, Action::Read(true)] {
        store.act(1, action).unwrap();
        let id = store.queued().unwrap()[0].id;
        store.undo(id).unwrap();
        assert_eq!(store.messages(1).unwrap(), std::slice::from_ref(&before), "{action:?}");
        assert_eq!(ids(&store, &View::Inbox), [1]);
    }
}

#[test]
fn forget_uids_keeps_bodies() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1), mail(2)]).unwrap();
    store.put_body(1, b"hello", "").unwrap();
    store.set_state(&SyncState { uidvalidity: 7, ..Default::default() }).unwrap();
    store.forget_uids().unwrap();
    assert!(store.uids().unwrap().is_empty());
    assert_eq!(store.state().unwrap(), None);
    // Numbered the other way around.
    store.put_headers(&[Header { uid: 2, ..mail(1) }]).unwrap();
    store.remove_without_uid().unwrap();
    assert_eq!(ids(&store, &View::Inbox), [1]);
    assert_eq!(store.body(1).unwrap().unwrap(), b"hello");
}

#[test]
fn removed_mail_is_gone_with_its_actions() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1), mail(2)]).unwrap();
    store.put_body(1, b"hello", "").unwrap();
    store.act(1, Action::Star(true)).unwrap();
    store.remove_uids(&[1]).unwrap();
    assert_eq!(ids(&store, &View::AllMail), [2]);
    assert_eq!(store.body(1).unwrap(), None);
    assert!(store.queued().unwrap().is_empty());
}

#[test]
fn missing_bodies_are_newest_first_and_not_too_big() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1), mail(2), Header { size: 9000, ..mail(3) }, mail(4), mail(5)]).unwrap();
    store.put_body(5, b"", "").unwrap();
    assert_eq!(store.missing_bodies(200, 5000, 10).unwrap(), [(4, 4), (2, 2)]);
    assert_eq!(store.missing_bodies(0, 5000, 1).unwrap(), [(4, 4)]);
}

#[test]
fn state_is_kept() {
    let (_folder, mut store) = store();
    assert_eq!(store.state().unwrap(), None);
    let state = SyncState { uidvalidity: 1, modseq: u64::MAX, highest_uid: 9, backfilled_to: Some(3) };
    store.set_state(&SyncState::default()).unwrap();
    store.set_state(&state).unwrap();
    assert_eq!(store.state().unwrap(), Some(state));
}

#[test]
fn two_connections_read_while_one_writes() {
    let (folder, mut writer) = store();
    let reader = Store::open(&folder.path().join("mail.db")).unwrap();
    writer.put_headers(&[mail(1)]).unwrap();
    let tx = writer.db.transaction().unwrap();
    tx.execute("DELETE FROM views", []).unwrap();
    assert_eq!(ids(&reader, &View::Inbox), [1]);
    drop(tx);
}

/// The sync looks something up, the window acts, the sync writes what it found: neither is turned
/// away, as the window waits until the sync is done.
#[test]
fn one_that_reads_and_then_writes_isnt_turned_away() {
    let (folder, mut worker) = store();
    let mut window = Store::open(&folder.path().join("mail.db")).unwrap();
    worker.put_headers(&[mail(1)]).unwrap();
    let tx = worker.db.transaction().unwrap();
    tx.query_row("SELECT COUNT(*) FROM messages", [], |row| row.get::<_, u32>(0)).unwrap();
    let acting = std::thread::spawn(move || window.act(1, Action::Star(true)));
    std::thread::sleep(Duration::from_millis(100));
    tx.execute("UPDATE messages SET server_seen = 1", []).unwrap();
    tx.commit().unwrap();
    acting.join().unwrap().unwrap();
}

#[test]
fn bodies_of_deleted_mail_arent_missing() {
    let (_folder, mut store) = store();
    store.put_headers(&[mail(1), mail(2)]).unwrap();
    store.act(1, Action::Delete).unwrap();
    assert_eq!(store.missing_bodies(0, 5000, 10).unwrap(), [(2, 2)]);
}

/// `cargo test --release -p wayemail-store -- --ignored --nocapture`
#[test]
#[ignore = "measures"]
fn a_hundred_thousand_messages() {
    let (_folder, mut store) = store();
    let all: Vec<_> = (1..=100_000).map(|n| Header { thrid: (n / 2).into(), ..mail(n) }).collect();
    store.put_headers(&all).unwrap();
    let began = std::time::Instant::now();
    let threads = ids(&store, &View::Inbox);
    let listed = began.elapsed();
    store.rows(&threads[..60]).unwrap();
    let read = began.elapsed();
    store.unread(&View::Inbox).unwrap();
    println!("list {listed:?}, with rows {read:?}, with unread {:?}", began.elapsed());
    assert!(read < Duration::from_millis(100));
}
