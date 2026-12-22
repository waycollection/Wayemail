use super::*;
use crate::parse::{Value, values};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    time::Instant,
};
use wayemail_auth::AccessToken;
use wayemail_store::Folder;

/// A server that expects lines and answers each with fixed bytes. `{tag}` in an answer becomes
/// the command's tag.
struct Script {
    steps: VecDeque<(&'static str, Vec<u8>)>,
    ready: VecDeque<u8>,
    sent: Vec<u8>,
    /// How many bytes come at a time.
    piece: usize,
}

impl Read for Script {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = into.len().min(self.piece).min(self.ready.len());
        for (at, byte) in self.ready.drain(..count).enumerate() {
            into[at] = byte;
        }
        Ok(count)
    }
}

impl Write for Script {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.sent.extend_from_slice(bytes);
        while let Some(end) = self.sent.windows(2).position(|two| two == b"\r\n") {
            let line: Vec<u8> = self.sent.drain(..end + 2).collect();
            let line = std::str::from_utf8(&line[..end]).unwrap();
            let (expected, reply) = self.steps.pop_front().unwrap_or_else(|| panic!("not expected: {line}"));
            // Continuations have no tag.
            let (tag, command) = line.split_once(' ').unwrap_or(("", line));
            assert_eq!(command, expected);
            let reply = replace(&reply, b"{tag}", tag.as_bytes());
            self.ready.extend(reply);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            assert!(self.steps.is_empty(), "never sent: {:?}", self.steps);
        }
    }
}

fn replace(text: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    match text.windows(from.len()).position(|part| part == from) {
        Some(at) => [&text[..at], to, &replace(&text[at + from.len()..], from, to)].concat(),
        None => text.to_vec(),
    }
}

fn client(steps: &[(&'static str, &str)]) -> Client<Script> {
    client_in_pieces(steps.iter().map(|(sent, reply)| (*sent, reply.as_bytes().to_vec())), 4096)
}

fn client_in_pieces(steps: impl Iterator<Item = (&'static str, Vec<u8>)>, piece: usize) -> Client<Script> {
    Client::new(Script {
        steps: steps.collect(),
        ready: b"* OK Gimap ready\r\n".iter().copied().collect(),
        sent: Vec::new(),
        piece,
    })
    .unwrap()
}

const LIST: (&str, &str) = (
    "LIST \"\" \"*\"",
    "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n\
     * LIST (\\All \\HasNoChildren) \"/\" \"[Gmail]/Tous les messages\"\r\n\
     * LIST (\\HasNoChildren \\Junk) \"/\" \"[Gmail]/Spam\"\r\n\
     * LIST (\\Drafts \\HasNoChildren) \"/\" \"[Gmail]/Brouillons\"\r\n\
     * LIST (\\HasNoChildren \\Trash) \"/\" \"[Gmail]/Corbeille\"\r\n{tag} OK Success\r\n",
);
const SELECT: (&str, &str) = (
    "SELECT \"[Gmail]/Tous les messages\" (CONDSTORE)",
    "* FLAGS (\\Answered \\Flagged \\Seen)\r\n* 17 EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 11] UIDs valid.\r\n\
     * OK [UIDNEXT 43] Predicted next UID.\r\n* OK [HIGHESTMODSEQ 9000000000]\r\n{tag} OK [READ-WRITE] Selected.\r\n",
);

/// A client with All Mail open, for which `steps` follow.
fn opened(steps: &[(&'static str, &str)]) -> Client<Script> {
    let mut client = client(&[&[LIST, SELECT], steps].concat());
    client.open(Folder::AllMail).unwrap().unwrap();
    client
}

#[test]
fn values_of_all_kinds() {
    let atom = |text: &str| Value::Atom(text.into());
    let text = |text: &str| Value::Text(text.into());
    assert_eq!(
        values(b"UID 4 (\\Seen \"a \\\"b\\\\\" NIL ()) BODY[HEADER.FIELDS (FROM TO)] {5}\r\na)\r\nb X"),
        [
            atom("UID"),
            atom("4"),
            Value::List(vec![atom("\\Seen"), text("a \"b\\"), atom("NIL"), Value::List(vec![])]),
            atom("BODY[HEADER.FIELDS (FROM TO)]"),
            text("a)\r\nb"),
            atom("X"),
        ]
    );
}

/// Whatever comes, reading it ends and doesn't panic.
#[test]
fn broken_values_are_read_as_far_as_they_go() {
    for broken in ["(", ")", "\"open", "{99}\r\nshort", "{x}", "((((", "BODY[", "\"\\", "{18446744073709551616}\r\n", ") a"] {
        values(broken.as_bytes());
    }
    let deep = "(".repeat(200_000);
    values(deep.as_bytes());
}

#[test]
fn finds_all_mail_by_attribute() {
    let mut client = client(&[LIST, SELECT]);
    assert_eq!(
        client.open(Folder::AllMail).unwrap().unwrap(),
        Selected { uidvalidity: 11, uidnext: 43, exists: 17, modseq: 9_000_000_000 }
    );
}

/// Google lets people hide All Mail from IMAP.
#[test]
fn all_mail_hidden_is_said() {
    let mut client = client(&[(LIST.0, "* LIST () \"/\" \"INBOX\"\r\n{tag} OK Success\r\n")]);
    let error = client.open(Folder::AllMail).unwrap_err();
    assert!(matches!(&error, ImapError::Refused(why) if why.contains("All Mail")), "{error:?}");
}

/// While another folder was open, All Mail's numbers came to mean other messages.
#[test]
fn nothing_is_done_to_numbers_that_changed_their_meaning() {
    const SPAM: (&str, &str) = ("SELECT \"[Gmail]/Spam\" (CONDSTORE)", "* 0 EXISTS\r\n* OK [UIDVALIDITY 5] x\r\n* OK [UIDNEXT 1] x\r\n{tag} OK Selected.\r\n");
    let renumbered = (SELECT.0, SELECT.1.replace("UIDVALIDITY 11", "UIDVALIDITY 12"));
    let mut client = opened(&[SPAM, (renumbered.0, &renumbered.1)]);
    client.open(Folder::Spam).unwrap().unwrap();
    let error = client.apply(Folder::AllMail, &[41], &Action::Archive).unwrap_err();
    assert_eq!(error, ImapError::Disconnected);
}

#[test]
fn everyone_an_answer_goes_to_is_known() {
    assert_eq!(crate::gmail::addresses("\"R, me@work\" <r@x.org>, list@y.org,\t<z@z.org>"), "r@x.org, list@y.org, z@z.org");
    assert_eq!(crate::gmail::addresses("nobody"), "");
}

const FETCH: &str = "UID FETCH 41:42 (UID X-GM-MSGID X-GM-THRID X-GM-LABELS FLAGS INTERNALDATE RFC822.SIZE BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS (FROM TO CC SUBJECT MESSAGE-ID IN-REPLY-TO REFERENCES REPLY-TO LIST-UNSUBSCRIBE LIST-ID PRECEDENCE)])";

#[test]
fn headers_are_read() {
    let head = "Subject: =?UTF-8?B?2YXYsdit2KjYpw==?=\r\nFrom: \"Haddad, Lina\" <lina@example.com>\r\nTo: Me <me@example.com>, b@example.com\r\nCc: c@example.com\r\nMessage-ID: <1@x>\r\nReferences: <0@x>\r\n\t<00@x>\r\nReply-To: \"R\" <r@x.org>\r\nList-Unsubscribe: <mailto:u@x>,\r\n <https://x/u>\r\n\r\n";
    let reply = format!(
        "* 16 FETCH (X-GM-THRID 1700000000000000001 X-GM-MSGID 1700000000000000002 X-GM-LABELS (\"\\\\Inbox\" \"\\\\Drafts\" \"Clients/&BkUGMQ-\" Travel) UID 41 RFC822.SIZE 5120 INTERNALDATE \"22-Dec-2026 01:30:05 +0200\" FLAGS (\\Seen \\Flagged) BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 10 1 NIL NIL NIL)(\"APPLICATION\" \"PDF\" (\"NAME\" \"a.pdf\") NIL NIL \"BASE64\" 900 NIL (\"ATTACHMENT\" (\"FILENAME\" \"a.pdf\")) NIL) \"MIXED\" (\"BOUNDARY\" \"x\") NIL NIL) BODY[HEADER.FIELDS (FROM TO SUBJECT)] {{{}}}\r\n{head})\r\n\
         * 17 FETCH (X-GM-THRID 5 X-GM-MSGID 6 X-GM-LABELS () UID 42 RFC822.SIZE 1 INTERNALDATE \" 1-Jan-2026 00:00:00 +0000\" FLAGS () BODYSTRUCTURE (\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 0 0 NIL NIL NIL) BODY[HEADER.FIELDS (FROM TO SUBJECT)] {{2}}\r\n\r\n)\r\n{{tag}} OK Success\r\n",
        head.len()
    );
    let headers = opened(&[(FETCH, &reply)]).headers(Folder::AllMail, 41, 42).unwrap();
    assert_eq!(
        headers[0],
        Header {
            msgid: 1_700_000_000_000_000_002,
            thrid: 1_700_000_000_000_000_001,
            uid: 41,
            subject: "مرحبا".into(),
            from_name: "Haddad, Lina".into(),
            from_address: "lina@example.com".into(),
            to: "Me, b@example.com".into(),
            date: 1_797_895_805,
            size: 5120,
            seen: true,
            starred: true,
            labels: vec!["\\Inbox".into(), "\\Draft".into(), "Clients/مر".into(), "Travel".into()],
            has_attachment: true,
            recipients: [("Me", "me@example.com", false), ("", "b@example.com", false), ("", "c@example.com", true)]
                .map(|(name, address, copied)| wayemail_store::Recipient { name: name.into(), address: address.into(), copied })
                .into(),
            message_id: "1@x".into(),
            refs: "0@x 00@x".into(),
            reply_to: "r@x.org".into(),
            bulk: true,
            unsubscribe: "<mailto:u@x>, <https://x/u>".into(),
        }
    );
    // Nothing in it at all, and it still comes.
    assert_eq!(
        headers[1],
        Header { msgid: 6, thrid: 5, uid: 42, date: 1_767_225_600, size: 1, ..Default::default() }
    );
}

/// A picture in a signature isn't an attachment.
#[test]
fn pictures_within_the_text_arent_attachments() {
    let reply = "* 1 FETCH (X-GM-THRID 5 X-GM-MSGID 6 X-GM-LABELS () UID 42 RFC822.SIZE 1 INTERNALDATE \"01-Jan-2026 00:00:00 +0000\" FLAGS () BODYSTRUCTURE ((\"TEXT\" \"HTML\" NIL NIL NIL \"7BIT\" 0 0 NIL NIL NIL)(\"IMAGE\" \"PNG\" (\"NAME\" \"logo.png\") \"<id>\" NIL \"BASE64\" 9 NIL (\"INLINE\" (\"FILENAME\" \"logo.png\")) NIL) \"RELATED\"))\r\n{tag} OK Success\r\n";
    let headers = opened(&[(FETCH, reply)]).headers(Folder::AllMail, 41, 42).unwrap();
    assert!(!headers[0].has_attachment);
}

#[test]
fn literals_split_across_reads() {
    let steps = [
        (LIST.0, LIST.1.into()),
        (SELECT.0, SELECT.1.into()),
        (
            "UID FETCH 42 (UID BODY.PEEK[])",
            b"* 17 FETCH (UID 42 BODY[] {21}\r\nSubject: a\r\n\r\n{3}\r\n\xff)\r\n)\r\n{tag} OK Success\r\n".to_vec(),
        ),
    ];
    let mut client = client_in_pieces(steps.into_iter(), 7);
    client.open(Folder::AllMail).unwrap().unwrap();
    assert_eq!(client.body(Folder::AllMail, 42).unwrap().unwrap(), b"Subject: a\r\n\r\n{3}\r\n\xff)");
}

#[test]
fn a_body_thats_gone_is_nothing() {
    let mut client = opened(&[("UID FETCH 42 (UID BODY.PEEK[])", "{tag} OK Success\r\n")]);
    assert_eq!(client.body(Folder::AllMail, 42).unwrap(), None);
}

#[test]
fn changes_since() {
    let mut client = opened(&[(
        "UID FETCH 1:* (UID FLAGS X-GM-LABELS) (CHANGEDSINCE 77)",
        "* 3 FETCH (X-GM-LABELS (\"\\\\Inbox\") UID 5 MODSEQ (78) FLAGS (\\Seen))\r\n* 3 EXPUNGE\r\n\
         * 4 FETCH (FLAGS (\\Seen))\r\n{tag} OK Success\r\n",
    )]);
    assert_eq!(
        client.changed_since(Folder::AllMail, 77).unwrap(),
        [Changed { uid: 5, seen: true, starred: false, labels: vec!["\\Inbox".into()] }]
    );
}

#[test]
fn every_uid() {
    let mut client = opened(&[("UID SEARCH ALL", "* SEARCH 3 1 2\r\n{tag} OK Success\r\n")]);
    assert_eq!(client.all_uids(Folder::AllMail).unwrap(), [1, 2, 3]);
}

#[test]
fn actions_are_sent() {
    let ok = "{tag} OK Success\r\n";
    let mut client = opened(&[
        ("UID STORE 42 -X-GM-LABELS.SILENT (\\Inbox)", ok),
        ("UID STORE 42 +FLAGS.SILENT (\\Flagged)", ok),
        ("UID STORE 42 -FLAGS.SILENT (\\Seen)", ok),
        ("UID MOVE 42 \"[Gmail]/Corbeille\"", ok),
        ("UID STORE 42 +FLAGS.SILENT (\\Seen)", "{tag} NO [CANNOT] Not allowed\r\n"),
    ]);
    client.apply(Folder::AllMail, &[42], &Action::Archive).unwrap();
    client.apply(Folder::AllMail, &[42], &Action::Star(true)).unwrap();
    client.apply(Folder::AllMail, &[42], &Action::Read(false)).unwrap();
    client.apply(Folder::AllMail, &[42], &Action::Delete).unwrap();
    assert_eq!(
        client.apply(Folder::AllMail, &[42], &Action::Read(true)),
        Err(ImapError::Refused("[CANNOT] Not allowed".into()))
    );
}

fn token() -> AccessToken {
    AccessToken::new("at".into(), Instant::now())
}

// user=me@gmail.com^Aauth=Bearer at^A^A
const AUTH: &str = "AUTHENTICATE XOAUTH2 dXNlcj1tZUBnbWFpbC5jb20BYXV0aD1CZWFyZXIgYXQBAQ==";

#[test]
fn signs_in() {
    let mut client = client(&[
        (AUTH, "* CAPABILITY IMAP4rev1 IDLE\r\n{tag} OK me@gmail.com authenticated (Success)\r\n"),
        ("CAPABILITY", "* CAPABILITY IMAP4rev1 CONDSTORE X-GM-EXT-1\r\n{tag} OK Thats all she wrote!\r\n"),
    ]);
    client.authenticate("me@gmail.com", &token()).unwrap();
    assert_eq!(client.capabilities().unwrap(), ["IMAP4rev1", "CONDSTORE", "X-GM-EXT-1"]);
}

/// Refused, Google first says why in a challenge, and waits for an empty line.
#[test]
fn refused_sign_in() {
    let mut client = client(&[(AUTH, "+ eyJzdGF0dXMiOiI0MDAifQ==\r\n"), ("", "w1 NO [AUTHENTICATIONFAILED] Invalid credentials\r\n")]);
    assert_eq!(client.authenticate("me@gmail.com", &token()), Err(ImapError::SignInRefused));
}

#[test]
fn closed_stream_is_disconnected() {
    let mut client = opened(&[("UID SEARCH ALL", "* SEARCH 3 1")]);
    assert_eq!(client.all_uids(Folder::AllMail), Err(ImapError::Disconnected));
    let mut client = opened(&[("UID SEARCH ALL", "* BYE Session expired\r\n")]);
    assert_eq!(client.all_uids(Folder::AllMail), Err(ImapError::Disconnected));
}

/// A literal can't make us set aside all of the memory.
#[test]
fn a_huge_literal_is_refused() {
    let mut client = opened(&[("UID SEARCH ALL", "* X {99999999999}\r\n")]);
    assert!(matches!(client.all_uids(Folder::AllMail), Err(ImapError::Protocol(_))));
}

#[test]
fn quoting() {
    assert_eq!(gmail::quote(r#"a "b" \c"#).unwrap(), r#""a \"b\" \\c""#);
    assert!(gmail::quote("a\r\nLOGOUT").is_err());
}

#[test]
fn labels_decode() {
    assert_eq!(gmail::decode_label(b"Clients/&BkUGMQ-"), "Clients/مر");
    assert_eq!(gmail::decode_label(b"R&-D"), "R&D");
    assert_eq!(gmail::decode_label("قهوة".as_bytes()), "قهوة");
    assert_eq!(gmail::decode_label(b"broken &zz"), "broken &zz");
}

/// Only a sign-in that's really refused asks the user to sign in again.
#[test]
fn a_busy_gmail_doesnt_refuse_the_sign_in() {
    for (reply, expected) in [
        ("{tag} NO [UNAVAILABLE] Temporary failure\r\n", ImapError::Busy("[UNAVAILABLE] Temporary failure".into())),
        ("{tag} NO [ALERT] Too many simultaneous connections. (Failure)\r\n", ImapError::Busy("[ALERT] Too many simultaneous connections. (Failure)".into())),
        ("{tag} NO [ALERT] Your account is not enabled for IMAP use.\r\n", ImapError::Refused("[ALERT] Your account is not enabled for IMAP use.".into())),
    ] {
        assert_eq!(client(&[(AUTH, reply)]).authenticate("me@gmail.com", &token()), Err(expected));
    }
}

#[test]
fn busy_and_refused_are_told_apart() {
    let mut client = opened(&[
        ("UID STORE 1 +FLAGS.SILENT (\\Seen)", "{tag} NO [OVERQUOTA] Account exceeded bandwidth limits\r\n"),
        ("UID STORE 1 +FLAGS.SILENT (\\Seen)", "{tag} NO [THROTTLED] Wait\r\n"),
        ("UID STORE 1 +FLAGS.SILENT (\\Seen)", "{tag} NO System Error (Failure)\r\n"),
        ("UID STORE 1 +FLAGS.SILENT (\\Seen)", "{tag} NO [NONEXISTENT] No such message\r\n"),
    ]);
    let mut apply = || client.apply(Folder::AllMail, &[1], &Action::Read(true)).unwrap_err();
    for _ in 0..3 {
        assert!(matches!(apply(), ImapError::Busy(_)));
    }
    assert!(matches!(apply(), ImapError::Refused(_)));
}

#[test]
fn mail_moves_between_folders() {
    let ok = "{tag} OK Success\r\n";
    let selected = "* 1 EXISTS\r\n* OK [UIDVALIDITY 12] .\r\n* OK [UIDNEXT 9] .\r\n{tag} OK Selected\r\n";
    let mut client = opened(&[
        ("UID STORE 42 +X-GM-LABELS.SILENT (\\Inbox)", ok),
        ("UID STORE 42 +X-GM-LABELS.SILENT (\"Clients/&BkUGMQ-\")", ok),
        ("UID MOVE 42 \"[Gmail]/Spam\"", ok),
        ("SELECT \"[Gmail]/Corbeille\" (CONDSTORE)", selected),
        ("UID MOVE 8 \"INBOX\"", ok),
        ("UID SEARCH ALL", "* SEARCH\r\n{tag} OK Success\r\n"),
    ]);
    client.apply(Folder::AllMail, &[42], &Action::Inbox).unwrap();
    client.apply(Folder::AllMail, &[42], &Action::Label("Clients/مر".into(), true)).unwrap();
    client.apply(Folder::AllMail, &[42], &Action::Spam).unwrap();
    client.apply(Folder::Trash, &[8], &Action::Inbox).unwrap();
    // Still there: not opened again.
    assert_eq!(client.all_uids(Folder::Trash).unwrap(), Vec::<u32>::new());
}

#[test]
fn labels_go_there_and_back() {
    for label in ["Travel", "R&D", "Clients/مر", "قهوة & more ☕️", ""] {
        assert_eq!(gmail::decode_label(gmail::encode_label(label).as_bytes()), label);
    }
}

#[test]
fn idling_ends_when_something_happens() {
    let mut client = opened(&[
        ("IDLE", "+ idling\r\n* OK Still here\r\n* 18 EXISTS\r\n"),
        // `DONE` has no tag, and the answer is to IDLE's.
        ("DONE", "w3 OK IDLE terminated (Success)\r\n"),
    ]);
    assert!(client.idle(std::time::Duration::from_secs(60), &|| false).unwrap());
}

#[test]
fn idling_ends_when_told_to() {
    let mut client = opened(&[("IDLE", "+ idling\r\n"), ("DONE", "w3 OK IDLE terminated (Success)\r\n")]);
    assert!(!client.idle(std::time::Duration::from_secs(60), &|| true).unwrap());
}

#[test]
fn many_are_done_at_once() {
    let mut client = opened(&[("UID STORE 1:3,7,9:10 +FLAGS.SILENT (\\Seen)", "{tag} OK Success\r\n")]);
    client.apply(Folder::AllMail, &[9, 3, 1, 2, 10, 7], &Action::Read(true)).unwrap();
}

#[test]
fn a_newer_draft_takes_the_place_of_the_one_before() {
    let mut client = opened(&[
        ("APPEND \"[Gmail]/Brouillons\" (\\Draft \\Seen) {5}", "+ go ahead\r\n"),
        ("draft", "w3 OK [APPENDUID 7 12] (Success)\r\n"),
        ("SELECT \"[Gmail]/Brouillons\"", "* OK [UIDVALIDITY 7] .\r\n{tag} OK Selected\r\n"),
        ("UID STORE 11 +FLAGS.SILENT (\\Deleted)", "{tag} OK Success\r\n"),
        ("UID EXPUNGE 11", "{tag} OK Success\r\n"),
        ("SELECT \"[Gmail]/Brouillons\"", "* OK [UIDVALIDITY 8] .\r\n{tag} OK Selected\r\n"),
    ]);
    assert_eq!(client.put_draft(b"draft", Some((7, 11))).unwrap(), Some((7, 12)));
    // Renumbered: nobody else's is taken away.
    client.remove_draft((7, 12)).unwrap();
}

#[test]
fn searching_at_gmail_in_any_script() {
    let mut client = opened(&[
        ("UID SEARCH CHARSET UTF-8 X-GM-RAW {13}", "+ go ahead\r\n"),
        ("from:قهوة", "* SEARCH 5 9\r\nw3 OK SEARCH completed (Success)\r\n"),
    ]);
    assert_eq!(client.search(Folder::AllMail, "from:قهوة").unwrap(), [5, 9]);
}
