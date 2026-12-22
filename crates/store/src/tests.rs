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
    store.put_headers(Folder::AllMail, std::slice::from_ref(&header)).unwrap();
    assert_eq!(ids(&store, &View::Inbox), [u64::MAX - 1]);
    assert_eq!(store.messages(Folder::AllMail, u64::MAX - 1).unwrap(), [header]);
}

#[test]
fn putting_twice_keeps_one_and_its_body() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    store.put_body(1, b"hello", "hello", "hello", "").unwrap();
    store.put_headers(Folder::AllMail, &[Header { seen: true, uid: 9, ..mail(1) }]).unwrap();
    assert_eq!(ids(&store, &View::Inbox), [1]);
    assert_eq!(store.uids(Folder::AllMail).unwrap(), [9]);
    assert!(store.messages(Folder::AllMail, 1).unwrap()[0].seen);
    assert_eq!(store.body(1).unwrap().unwrap(), b"hello");
    assert_eq!(store.rows(Folder::AllMail, &[1]).unwrap()[0].snippet, "hello");
}

#[test]
fn threads_are_newest_first() {
    let (_folder, mut store) = store();
    // 1 has the oldest message, and a new one.
    let reply = Header { thrid: 1, seen: true, starred: true, has_attachment: true, ..mail(4) };
    store.put_headers(Folder::AllMail, &[mail(1), mail(2), mail(3), reply]).unwrap();
    store.put_body(4, b"x", "the newest text", "the newest text", "").unwrap();
    assert_eq!(ids(&store, &View::Inbox), [1, 3, 2]);
    let row = &store.rows(Folder::AllMail, &[1]).unwrap()[0];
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
            ..Default::default()
        }
    );
}

#[test]
fn rows_keep_the_order_asked_for() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1), mail(2), mail(3)]).unwrap();
    let rows = store.rows(Folder::AllMail, &[2, 77, 3, 1]).unwrap();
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
    store.put_headers(Folder::AllMail, &[named(1, "bob", "C"), named(2, "Ann", "b"), named(3, "Cy", "A")]).unwrap();
    let sorted = |by, descending| store.thread_ids(&View::Inbox, Sort { by, descending }).unwrap();
    assert_eq!(sorted(Column::From, false), [2, 1, 3]);
    assert_eq!(sorted(Column::Subject, true), [1, 2, 3]);
    assert_eq!(sorted(Column::Date, false), [1, 2, 3]);
}

#[test]
fn a_thread_only_sent_shows_who_to() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[Header { labels: vec!["\\Sent".into()], to: "Lina".into(), ..mail(1) }]).unwrap();
    assert_eq!(store.rows(Folder::AllMail, &[1]).unwrap()[0].senders, "To: Lina");
    assert_eq!(ids(&store, &View::Sent), [1]);
}

#[test]
fn a_sender_without_a_name_shows_the_address() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[Header { from_name: String::new(), ..mail(1) }]).unwrap();
    assert_eq!(store.rows(Folder::AllMail, &[1]).unwrap()[0].senders, "1@example.com");
}

#[test]
fn labels_and_unread() {
    let (_folder, mut store) = store();
    let labeled = Header { labels: vec!["Clients/Invoices".into(), "\\Important".into()], ..mail(2) };
    let second = Header { thrid: 1, ..mail(3) };
    store.put_headers(Folder::AllMail, &[mail(1), labeled, second]).unwrap();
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
    store.put_headers(Folder::AllMail, &[mail(1), labeled, Header { seen: true, starred: true, ..mail(3) }]).unwrap();
    let unread = store.unread_by_view().unwrap();
    assert_eq!(unread.get(&View::Inbox), Some(&1));
    assert_eq!(unread.get(&View::AllMail), Some(&1));
    assert_eq!(unread.get(&View::Label("Travel".into())), Some(&1));
    assert_eq!(unread.get(&View::Starred), None);
}

#[test]
fn archiving_leaves_inbox_but_not_all_mail() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    store.act(&[(1, Action::Archive)], 0).unwrap();
    assert!(ids(&store, &View::Inbox).is_empty());
    assert_eq!(ids(&store, &View::AllMail), [1]);
    assert_eq!(store.queued(0).unwrap()[0].action, Action::Archive);
}

#[test]
fn deleting_hides_everywhere() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    store.act(&[(1, Action::Star(true))], 0).unwrap();
    store.act(&[(1, Action::Delete)], 0).unwrap();
    for view in [View::Inbox, View::AllMail, View::Starred] {
        assert!(ids(&store, &view).is_empty(), "{view:?}");
    }
    assert!(store.messages(Folder::AllMail, 1).unwrap().is_empty());
    assert_eq!(store.unread(&View::AllMail).unwrap(), 0);
}

/// One deleted message leaves the rest of its thread.
#[test]
fn a_deleted_message_leaves_its_thread() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1), Header { thrid: 1, ..mail(2) }]).unwrap();
    store.act(&[(2, Action::Delete)], 0).unwrap();
    let row = &store.rows(Folder::AllMail, &[1]).unwrap()[0];
    assert_eq!((row.count, row.date, row.senders.as_str()), (1, 100, "Sender 1"));
}

#[test]
fn queued_actions_win_over_what_google_says() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    store.act(&[(1, Action::Star(true))], 0).unwrap();
    store.act(&[(1, Action::Archive)], 0).unwrap();
    let inbox = ["\\Inbox".to_owned(), "New".to_owned()];
    store.update_flags(Folder::AllMail, 1, true, false, &inbox).unwrap();
    let shown = &store.messages(Folder::AllMail, 1).unwrap()[0];
    assert!(shown.seen && shown.starred);
    assert_eq!(shown.labels, ["New"]);
    store.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    assert_eq!(ids(&store, &View::Starred), [1]);
    assert!(ids(&store, &View::Inbox).is_empty());
}

#[test]
fn what_is_done_stays_until_google_says_otherwise() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    store.act(&[(1, Action::Star(true))], 0).unwrap();
    store.act(&[(1, Action::Read(true))], 0).unwrap();
    for queued in store.queued(0).unwrap() {
        store.done(&[queued.id]).unwrap();
    }
    assert!(store.queued(0).unwrap().is_empty());
    let shown = &store.messages(Folder::AllMail, 1).unwrap()[0];
    assert!(shown.seen && shown.starred);
    store.update_flags(Folder::AllMail, 1, true, false, &["\\Inbox".into()]).unwrap();
    assert!(ids(&store, &View::Starred).is_empty());
}

#[test]
fn undo_goes_back_to_what_google_said() {
    let (_folder, mut store) = store();
    let before = mail(1);
    store.put_headers(Folder::AllMail, std::slice::from_ref(&before)).unwrap();
    for action in [Action::Star(true), Action::Archive, Action::Delete, Action::Read(true)] {
        store.act(&[(1, action.clone())], 0).unwrap();
        let id = store.queued(0).unwrap()[0].id;
        store.undo(&[id]).unwrap();
        assert_eq!(store.messages(Folder::AllMail, 1).unwrap(), std::slice::from_ref(&before), "{action:?}");
        assert_eq!(ids(&store, &View::Inbox), [1]);
    }
}

#[test]
fn forget_uids_keeps_bodies() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1), mail(2)]).unwrap();
    store.put_body(1, b"hello", "", "", "").unwrap();
    store.set_state(Folder::AllMail, &SyncState { uidvalidity: 7, ..Default::default() }).unwrap();
    store.forget_uids(Folder::AllMail).unwrap();
    assert!(store.uids(Folder::AllMail).unwrap().is_empty());
    assert_eq!(store.state(Folder::AllMail).unwrap(), None);
    // Numbered the other way around.
    store.put_headers(Folder::AllMail, &[Header { uid: 2, ..mail(1) }]).unwrap();
    assert_eq!(store.without_uid(Folder::AllMail).unwrap(), [2]);
    store.remove(&[2]).unwrap();
    assert_eq!(ids(&store, &View::Inbox), [1]);
    assert_eq!(store.body(1).unwrap().unwrap(), b"hello");
}

#[test]
fn removed_mail_is_gone_with_its_actions() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1), mail(2)]).unwrap();
    store.put_body(1, b"hello", "", "", "").unwrap();
    store.act(&[(1, Action::Star(true))], 0).unwrap();
    store.remove_uids(Folder::AllMail, &[1]).unwrap();
    assert_eq!(ids(&store, &View::AllMail), [2]);
    assert_eq!(store.body(1).unwrap(), None);
    assert!(store.queued(0).unwrap().is_empty());
}

#[test]
fn missing_bodies_are_newest_first_and_not_too_big() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1), mail(2), Header { size: 9000, ..mail(3) }, mail(4), mail(5)]).unwrap();
    store.put_body(5, b"", "", "", "").unwrap();
    assert_eq!(store.missing_bodies(200, 5000, 10).unwrap(), [4, 2]);
    assert_eq!(store.missing_bodies(0, 5000, 1).unwrap(), [4]);
}

#[test]
fn state_is_kept() {
    let (_folder, mut store) = store();
    assert_eq!(store.state(Folder::AllMail).unwrap(), None);
    let state = SyncState { uidvalidity: 1, modseq: u64::MAX, highest_uid: 9, backfilled_to: Some(3) };
    store.set_state(Folder::AllMail, &SyncState::default()).unwrap();
    store.set_state(Folder::AllMail, &state).unwrap();
    assert_eq!(store.state(Folder::AllMail).unwrap(), Some(state));
}

#[test]
fn two_connections_read_while_one_writes() {
    let (folder, mut writer) = store();
    let reader = Store::open(&folder.path().join("mail.db")).unwrap();
    writer.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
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
    worker.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    let tx = worker.db.transaction().unwrap();
    tx.query_row("SELECT COUNT(*) FROM messages", [], |row| row.get::<_, u32>(0)).unwrap();
    let acting = std::thread::spawn(move || window.act(&[(1, Action::Star(true))], 0));
    std::thread::sleep(Duration::from_millis(100));
    tx.execute("UPDATE messages SET server_seen = 1", []).unwrap();
    tx.commit().unwrap();
    acting.join().unwrap().unwrap();
}

#[test]
fn bodies_of_deleted_mail_arent_missing() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1), mail(2)]).unwrap();
    store.act(&[(1, Action::Delete)], 0).unwrap();
    assert_eq!(store.missing_bodies(0, 5000, 10).unwrap(), [2]);
}

/// What version 1 kept is all still there.
#[test]
fn the_first_version_is_brought_up_to_date() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("mail.db");
    let old = Connection::open(&file).unwrap();
    old.execute_batch(include_str!("schema_v1.sql")).unwrap();
    old.execute_batch(
        "PRAGMA user_version = 1;
         INSERT INTO messages (msgid, thrid, uid, subject, from_name, from_address, to_whom, date, size, has_attachment,
             snippet, has_body, server_seen, server_starred, server_labels, server_trashed, seen, starred)
         VALUES (1, 1, 7, 's', 'n', 'a', 't', 5, 9, 0, 'snip', 1, 0, 1, '[\"\\\\Inbox\"]', 0, 0, 1),
                (2, 2, 8, 's', 'n', 'a', 't', 6, 9, 0, '', 0, 0, 0, '[]', 1, 0, 0);
         INSERT INTO views VALUES ('\\Inbox', 1, 1, 5), ('', 1, 1, 5), ('\\Starred', 1, 1, 5);
         INSERT INTO bodies VALUES (1, x'00');
         INSERT INTO actions (msgid, kind, turned_on) VALUES (1, 'read', 1);
         INSERT INTO sync VALUES (1, 3, 4, 8, NULL);",
    )
    .unwrap();
    drop(old);
    for _ in 0..2 {
        let store = Store::open(&file).unwrap();
        assert_eq!(ids(&store, &View::Inbox), [1]);
        assert_eq!(store.place_of(1).unwrap(), Some((Folder::AllMail, 7)));
        assert_eq!(store.place_of(2).unwrap(), None);
        assert_eq!(store.rows(Folder::AllMail, &[1]).unwrap()[0].snippet, "snip");
        assert_eq!(store.queued(0).unwrap()[0].action, Action::Read(true));
        let state = store.state(Folder::AllMail).unwrap().unwrap();
        // Everything's asked for once more, for what the first versions didn't keep.
        assert_eq!((state.highest_uid, state.backfilled_to), (8, Some(9)));
        assert_eq!(store.unindexed(9).unwrap(), [1]);
        assert_eq!(store.state(Folder::Trash).unwrap(), None);
    }
}

#[test]
fn archived_mail_is_found_and_goes_back() {
    let (_folder, mut store) = store();
    let sent = Header { labels: vec!["\\Sent".into()], ..mail(3) };
    store.put_headers(Folder::AllMail, &[mail(1), mail(2), sent]).unwrap();
    store.act(&[(1, Action::Archive), (2, Action::Archive)], 0).unwrap();
    assert_eq!(ids(&store, &View::Archived), [2, 1]);
    store.act(&[(1, Action::Inbox)], 0).unwrap();
    assert_eq!((ids(&store, &View::Archived), ids(&store, &View::Inbox)), (vec![2], vec![1]));
}

#[test]
fn undoing_before_its_due_is_as_if_it_never_was() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1), mail(2)]).unwrap();
    let undo = store.act(&[(1, Action::Delete), (2, Action::Delete)], 100).unwrap();
    assert!(store.queued(99).unwrap().is_empty());
    assert_eq!(store.next_due(99).unwrap(), Some(100));
    assert_eq!(ids(&store, &View::Trash), [2, 1]);
    // Something done later to the same message waits for it.
    store.act(&[(1, Action::Read(true))], 0).unwrap();
    assert!(store.queued(99).unwrap().is_empty());
    assert_eq!(store.undo(&undo).unwrap(), 2);
    assert_eq!(store.undo(&undo).unwrap(), 0);
    assert_eq!(ids(&store, &View::Inbox), [2, 1]);
    assert_eq!(store.queued(99).unwrap().len(), 1);
}

#[test]
fn moved_mail_gets_its_new_number_from_its_new_folder() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    store.put_body(1, b"kept", "", "", "").unwrap();
    let id = store.act(&[(1, Action::Delete)], 0).unwrap()[0];
    store.done(&[id]).unwrap();
    assert_eq!(store.place_of(1).unwrap(), None);
    // The number it had is somebody else's now, or nobody's.
    store.remove_uids(Folder::AllMail, &[1]).unwrap();
    assert_eq!(ids(&store, &View::Trash), [1]);
    store.put_headers(Folder::Trash, &[Header { uid: 40, ..mail(1) }]).unwrap();
    assert_eq!(store.place_of(1).unwrap(), Some((Folder::Trash, 40)));
    assert_eq!(store.rows(Folder::Trash, &[1]).unwrap().len(), 1);
    assert!(store.rows(Folder::AllMail, &[1]).unwrap().is_empty());
    store.act(&[(1, Action::Inbox)], 0).unwrap();
    assert_eq!(ids(&store, &View::Inbox), [1]);
    assert_eq!(store.body(1).unwrap().unwrap(), b"kept");
}

#[test]
fn labels_go_on_and_off() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    store.act(&[(1, Action::Label("Travel".into(), true))], 0).unwrap();
    assert_eq!(ids(&store, &View::Label("Travel".into())), [1]);
    store.act(&[(1, Action::Label("Travel".into(), false))], 0).unwrap();
    assert!(store.labels().unwrap().is_empty());
}

#[test]
fn snoozed_mail_leaves_the_inbox_until_its_time() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1), mail(2)]).unwrap();
    store.snooze(1, Some(500)).unwrap();
    assert_eq!((ids(&store, &View::Inbox), ids(&store, &View::Snoozed)), (vec![2], vec![1]));
    // Still so when Google says something about it.
    store.update_flags(Folder::AllMail, 1, true, false, &["\\Inbox".into()]).unwrap();
    assert_eq!(ids(&store, &View::Inbox), [2]);
    assert!(store.snoozed_until(499).unwrap().is_empty());
    assert_eq!(store.snoozed_until(500).unwrap(), [1]);
    store.snooze(1, None).unwrap();
    assert_eq!(ids(&store, &View::Inbox), [2, 1]);
}

fn to(name: &str, address: &str) -> Recipient {
    Recipient { name: name.into(), address: address.into(), copied: false }
}

#[test]
fn subscriptions_can_be_left_out() {
    let (_folder, mut store) = store();
    let news = Header { bulk: true, unsubscribe: "<https://x>".into(), ..mail(2) };
    store.put_headers(Folder::AllMail, &[mail(1), news, Header { seen: true, ..mail(3) }]).unwrap();
    let list = |filter| -> Vec<u64> {
        store.list(&View::Inbox, Sort::default(), filter).unwrap().into_iter().map(|place| place.thrid).collect()
    };
    assert_eq!(list(Filter::Everything), [3, 2, 1]);
    assert_eq!(list(Filter::NoSubscriptions), [3, 1]);
    assert_eq!(list(Filter::OnlySubscriptions), [2]);
    assert_eq!(list(Filter::Unread), [2, 1]);
    assert!(store.rows(Folder::AllMail, &[2]).unwrap()[0].bulk);
}

#[test]
fn searching_as_in_gmail() {
    let (_folder, mut store) = store();
    let mut lina = Header { from_name: "Lina Haddad".into(), from_address: "lina@example.com".into(), subject: "Hiking plan".into(), has_attachment: true, ..mail(1) };
    lina.recipients = vec![to("Omar", "omar@example.com")];
    let omar = Header { from_name: "Omar".into(), seen: true, starred: true, labels: vec!["Travel".into()], subject: "Re: Hiking".into(), size: 5_000_000, ..mail(2) };
    store.put_headers(Folder::AllMail, &[lina, omar, Header { subject: "قهوة الصباح".into(), ..mail(3) }]).unwrap();
    store.put_body(1, b"x", "", "Meet at the north car park at eight", "ridge-trail.pdf").unwrap();
    let find = |typed: &str| -> Vec<u64> {
        store.search(&Query::read(typed, 1000, 0), 50).unwrap().into_iter().map(|place| place.thrid).collect()
    };
    assert_eq!(find("hik"), [2, 1]);
    assert_eq!(find("hiking plan"), [1]);
    assert_eq!(find("from:lina"), [1]);
    assert_eq!(find("from:lina@example.com"), [1]);
    assert_eq!(find("to:omar"), [1]);
    assert_eq!(find("\"north car\""), [1]);
    assert!(find("\"car north\"").is_empty());
    assert_eq!(find("hiking -plan "), [2]);
    assert_eq!(find("filename:ridge"), [1]);
    assert_eq!(find("has:attachment"), [1]);
    assert_eq!(find("is:unread hiking"), [1]);
    assert_eq!(find("is:starred"), [2]);
    assert_eq!(find("label:travel"), [2]);
    assert_eq!(find("in:inbox hiking"), [1]);
    assert_eq!(find("larger:1m"), [2]);
    assert_eq!(find("قهو"), [3]);
    assert_eq!(find("HIKING"), [2, 1]);
    // Dates here are from 1970's first minutes.
    assert_eq!(find("before:1970/01/02").len(), 3);
    assert_eq!(find("after:1970-01-02").len(), 0);
}

/// Whatever's typed is looked for, or not; it's never an error.
#[test]
fn nothing_typed_breaks_the_search() {
    let (_folder, mut store) = store();
    store.put_headers(Folder::AllMail, &[mail(1)]).unwrap();
    for typed in ["\"", "(", "from:", "from:\"", "-", "--", "a OR", "AND", "NOT x", "*", "subject:*", "NEAR(a", "a:b:c", "{x}", "before:x", "older_than:é", "larger:x", "^", "''", "-from:x", "“a”", "\0"] {
        store.search(&Query::read(typed, 0, 0), 5).unwrap();
    }
    assert!(Query::read("  ", 0, 0).is_empty());
}

#[test]
fn people_written_to_come_first() {
    let (_folder, mut store) = store();
    let sent = |n: u32, address: &str, name: &str| Header { labels: vec!["\\Sent".into()], recipients: vec![to(name, address)], ..mail(n) };
    store.put_headers(Folder::AllMail, &[
        sent(1, "omar@example.com", "Omar Saleh"),
        sent(2, "OMAR@example.com", ""),
        Header { from_name: "Omnia".into(), from_address: "omnia@example.com".into(), ..mail(3) },
        Header { from_name: "Om News".into(), from_address: "om@news.example".into(), bulk: true, ..mail(4) },
    ]).unwrap();
    // Again: nobody counts twice.
    store.put_headers(Folder::AllMail, &[sent(1, "omar@example.com", "Omar Saleh")]).unwrap();
    let found = store.people("om", 9).unwrap();
    assert_eq!(found.iter().map(|person| person.name.as_str()).collect::<Vec<_>>(), ["Omar Saleh", "Omnia"]);
    assert_eq!(store.people("sal", 9).unwrap()[0].address.to_lowercase(), "omar@example.com");
    assert!(store.people("%", 9).unwrap().is_empty());
    assert!(store.wrote_to("Omar@Example.com").unwrap() && !store.wrote_to("omnia@example.com").unwrap());
    assert_eq!(store.habits("omar@example.com").unwrap().written, 2);
}

#[test]
fn drafts_and_what_is_sent() {
    let (_folder, mut store) = store();
    let draft = store.put_draft(None, "one", 10).unwrap();
    assert_eq!(store.put_draft(Some(draft), "two", 20).unwrap(), draft);
    assert!(store.unsynced_drafts(19).unwrap().is_empty());
    assert_eq!(store.unsynced_drafts(20).unwrap()[0].content, "two");
    // Changed while its copy was on its way: still behind.
    store.put_draft(Some(draft), "three", 30).unwrap();
    store.draft_synced(draft, 20, Some((1, 5))).unwrap();
    assert_eq!(store.unsynced_drafts(99).unwrap()[0].copy, Some((1, 5)));
    store.draft_synced(draft, 30, Some((1, 6))).unwrap();
    assert!(store.unsynced_drafts(99).unwrap().is_empty());
    store.remove_draft(draft).unwrap();
    assert_eq!(store.stale_copies().unwrap(), [(1, 6)]);
    // Its newest copy arrived there only after it was thrown away.
    store.draft_synced(draft, 40, Some((1, 7))).unwrap();
    store.forget_copy((1, 6)).unwrap();
    assert_eq!(store.stale_copies().unwrap(), [(1, 7)]);

    let message = store.send(b"raw", "me@x", &["a@x".into()], 100, "written", "1@x").unwrap();
    assert_eq!(store.hand_over(99).unwrap(), None);
    assert_eq!(store.next_outgoing(99).unwrap(), Some(100));
    store.delay_outgoing(message, "no", 200).unwrap();
    assert_eq!(store.outbox().unwrap()[0].problem, "no");
    let (content, draft) = store.call_back(message, 150).unwrap().unwrap();
    assert_eq!((content.as_str(), store.drafts().unwrap()[0].id), ("written", draft));
    assert!(store.outbox().unwrap().is_empty() && store.call_back(message, 150).unwrap().is_none());
}

/// Undo must not say that it worked while the message goes out.
#[test]
fn what_is_handed_over_isnt_called_back_or_given_again() {
    let (_folder, mut store) = store();
    let message = store.send(b"raw", "me@x", &["a@x".into()], 100, "written", "1@x").unwrap();
    assert_eq!(store.hand_over(100).unwrap().unwrap().id, message);
    assert_eq!(store.hand_over(900).unwrap(), None);
    assert_eq!(store.call_back(message, 100).unwrap(), None);
    store.send_now(message, 100).unwrap();
    assert_eq!(store.outbox().unwrap()[0].stands, Stands::HandedOver);
    // The user sees to it.
    store.stick(message, "no").unwrap();
    assert_eq!((store.hand_over(900).unwrap(), store.next_outgoing(0).unwrap()), (None, None));
    store.send_now(message, 950).unwrap();
    assert_eq!(store.hand_over(950).unwrap().unwrap().id, message);
}

#[test]
fn what_is_worked_out_shows_in_the_list() {
    let (_folder, mut store) = store();
    let mut mine = Header { recipients: vec![to("", "me@x")], ..mail(1) };
    mine.labels.push("\\Important".into());
    store.put_headers(Folder::AllMail, &[mine]).unwrap();
    let unsorted = &store.unsorted("ME@x", 9).unwrap()[0];
    assert!(unsorted.to_me && unsorted.important && !unsorted.answered);
    store.set_priorities(&[(1, 0.9, "You often reply".into())]).unwrap();
    assert!(store.unsorted("me@x", 9).unwrap().is_empty());
    assert!(store.unsummarized(0, 9).unwrap().is_empty());
    store.put_body(1, b"x", "", "", "").unwrap();
    assert_eq!(store.unsummarized(0, 9).unwrap(), [1]);
    store.set_summary(1, Some("Asks for the plan")).unwrap();
    store.set_deadline(1, Some(777)).unwrap();
    let row = &store.rows(Folder::AllMail, &[1]).unwrap()[0];
    assert_eq!((row.summary.as_str(), row.deadline, row.reason.as_str()), ("Asks for the plan", Some(777), "You often reply"));
    assert_eq!(store.top(&View::Inbox, 0).unwrap(), [1]);
    assert!(store.top(&View::Inbox, 101).unwrap().is_empty());
    // What the user does has it looked at again.
    store.habit("1@example.com", Habit::Deleted).unwrap();
    assert_eq!(store.unsorted("me@x", 9).unwrap().len(), 1);
    assert_eq!(store.habits("1@example.com").unwrap().deleted, 1);
}

/// `cargo test --release -p wayemail-store -- --ignored --nocapture`
#[test]
#[ignore = "measures"]
fn a_hundred_thousand_messages() {
    let (_folder, mut store) = store();
    let all: Vec<_> = (1..=100_000).map(|n| Header { thrid: (n / 2).into(), ..mail(n) }).collect();
    store.put_headers(Folder::AllMail, &all).unwrap();
    let began = std::time::Instant::now();
    let threads = ids(&store, &View::Inbox);
    let listed = began.elapsed();
    store.rows(Folder::AllMail, &threads[..60]).unwrap();
    let read = began.elapsed();
    store.unread(&View::Inbox).unwrap();
    println!("list {listed:?}, with rows {read:?}, with unread {:?}", began.elapsed());
    assert!(read < Duration::from_millis(100));
}
