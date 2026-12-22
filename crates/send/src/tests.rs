use super::*;
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    time::Instant,
};
use wayemail_auth::AccessToken;

/// A server that expects lines and answers each; what comes after `DATA` is kept as one.
struct Script {
    steps: VecDeque<(&'static str, &'static str)>,
    ready: VecDeque<u8>,
    sent: Vec<u8>,
    data: bool,
}

fn script(steps: &[(&'static str, &'static str)]) -> Script {
    let mut all = vec![("EHLO [127.0.0.1]", "250-smtp.gmail.com at your service\r\n250 AUTH XOAUTH2\r\n")];
    all.extend(steps);
    Script { steps: all.into(), ready: b"220 smtp.gmail.com ESMTP\r\n".iter().copied().collect(), sent: vec![], data: false }
}

impl Read for Script {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = into.len().min(self.ready.len());
        for (at, byte) in self.ready.drain(..count).enumerate() {
            into[at] = byte;
        }
        Ok(count)
    }
}

impl Write for Script {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.sent.extend_from_slice(bytes);
        loop {
            let end: &[u8] = if self.data { b"\r\n.\r\n" } else { b"\r\n" };
            let Some(at) = self.sent.windows(end.len()).position(|part| part == end) else {
                return Ok(bytes.len());
            };
            let line: Vec<u8> = self.sent.drain(..at + end.len()).collect();
            let line = String::from_utf8_lossy(&line[..at]).into_owned();
            let (expected, reply) = self.steps.pop_front().unwrap_or_else(|| panic!("not expected: {line}"));
            assert_eq!(line, expected);
            self.data = reply.starts_with("354");
            self.ready.extend(reply.bytes());
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn to(addresses: &[&str]) -> Vec<String> {
    addresses.iter().map(|address| (*address).to_owned()).collect()
}

#[test]
fn a_message_goes_over_whole() {
    let mut smtp = Smtp::new(script(&[
        ("MAIL FROM:<me@gmail.com>", "250 OK\r\n"),
        ("RCPT TO:<a@example.com>", "250 OK\r\n"),
        ("RCPT TO:<b@example.com>", "250 OK\r\n"),
        ("DATA", "354 Go ahead\r\n"),
        ("Subject: x\r\n\r\n..a dot\r\nfirst\r\n..", "250 OK sent\r\n"),
    ]))
    .unwrap();
    smtp.send("me@gmail.com", &to(&["a@example.com", "b@example.com"]), b"Subject: x\n\r\n.a dot\r\nfirst\n.\r\n").unwrap();
}

#[test]
fn nobody_gets_it_unless_all_do() {
    let mut smtp = Smtp::new(script(&[
        ("MAIL FROM:<me@gmail.com>", "250 OK\r\n"),
        ("RCPT TO:<a@example.com>", "250 OK\r\n"),
        ("RCPT TO:<gone@example.com>", "550-5.1.1 No such user\r\n550 5.1.1 here\r\n"),
        ("RSET", "250 OK\r\n"),
    ]))
    .unwrap();
    let error = smtp.send("me@gmail.com", &to(&["a@example.com", "gone@example.com"]), b"x");
    assert_eq!(error, Err(SendError::Never("gone@example.com: 5.1.1 No such user 5.1.1 here".into())));
}

#[test]
fn what_may_pass_is_told_from_what_wont() {
    let steps = |reply| [("MAIL FROM:<me@gmail.com>", reply)];
    let send = |reply| Smtp::new(script(&steps(reply))).unwrap().send("me@gmail.com", &to(&["a@example.com"]), b"x");
    assert!(matches!(send("421 Try again later\r\n"), Err(SendError::Later(_))));
    assert!(matches!(send("550 Daily limit\r\n"), Err(SendError::Never(_))));
    assert!(matches!(send(""), Err(SendError::Later(_))));
    let mut smtp = Smtp::new(script(&[])).unwrap();
    for bad in ["a@x>\r\nRCPT TO:<b@x", "", "a b@x"] {
        assert!(matches!(smtp.send("me@gmail.com", &to(&[bad]), b"x"), Err(SendError::Never(_))), "{bad}");
    }
    assert!(matches!(smtp.send("me@gmail.com", &[], b"x"), Err(SendError::Never(_))));
}

#[test]
fn signing_in() {
    const AUTH: &str = "AUTH XOAUTH2 dXNlcj1tZUBnbWFpbC5jb20BYXV0aD1CZWFyZXIgYXQBAQ==";
    let token = AccessToken::new("at".into(), Instant::now());
    Smtp::new(script(&[(AUTH, "235 Accepted\r\n")])).unwrap().authenticate("me@gmail.com", &token).unwrap();
    let mut refused = Smtp::new(script(&[(AUTH, "334 eyJz\r\n"), ("", "535 Not accepted\r\n")])).unwrap();
    assert_eq!(refused.authenticate("me@gmail.com", &token), Err(SendError::SignInRefused));
}

fn person(name: &str, address: &str) -> Person {
    Person { name: name.into(), address: address.into() }
}

fn composed() -> Composed {
    Composed {
        from: person("Me", "me@gmail.com"),
        to: vec![person("حداد, Lina", "lina@example.com")],
        bcc: vec![person("", "secret@example.com"), person("", "LINA@example.com")],
        subject: "مرحبا\r\nBcc: evil@example.com".into(),
        html: "<b>Hi</b>".into(),
        text: "Hi".into(),
        message_id: Composed::new_id("me@gmail.com"),
        answers: "one@example.com".into(),
        references: "zero@example.com".into(),
        attached: vec![Attached::Bytes { name: "a.txt".into(), kind: "text/plain".into(), content: "QUJD".into() }],
        ..Default::default()
    }
}

#[test]
fn a_message_reads_back_as_it_was_written() {
    let written = composed();
    let raw = written.raw(true).unwrap();
    let read = Composed::read(&raw).unwrap();
    assert_eq!((read.to, read.from), (written.to.clone(), written.from.clone()));
    // A line break in it can't begin a header of its own.
    assert_eq!(read.subject.split_whitespace().next(), Some("مرحبا"));
    assert_eq!(read.bcc.len(), 2);
    assert!(read.html.contains("<b>Hi</b>") && read.text == "Hi");
    assert_eq!(read.message_id, written.message_id);
    assert_eq!((read.answers.as_str(), read.references.as_str()), ("one@example.com", "zero@example.com one@example.com"));
    assert_eq!(read.attached, written.attached);
}

#[test]
fn hidden_recipients_stay_hidden() {
    let raw = String::from_utf8(composed().raw(false).unwrap()).unwrap();
    assert!(!raw.contains("secret@example.com") && !raw.to_lowercase().contains("\nbcc:"), "{raw}");
    assert_eq!(composed().everyone(), ["lina@example.com", "secret@example.com"]);
}

#[test]
fn a_file_that_is_gone_is_said() {
    let composed = Composed { attached: vec![Attached::File("/nowhere/plan.pdf".into())], ..composed() };
    assert!(composed.raw(false).unwrap_err().starts_with("plan.pdf can't be read"));
}

#[test]
fn drafts_keep_everything() {
    let written = composed();
    assert_eq!(Composed::from_content(&written.to_content()).unwrap(), written);
    // From another version, with less in it.
    assert_eq!(Composed::from_content(r#"{"subject":"x","new":1}"#).unwrap().subject, "x");
    assert!(Composed::default().is_empty() && !written.is_empty());
}

#[test]
fn people_as_typed() {
    let (people, wrong) = read_people("Lina <lina@example.com>, omar@example.com; \"Doe, Jo\" <jo@x.org>\n nobody, a@b, @x.y, a@@x.y,");
    assert_eq!(people, [person("Lina", "lina@example.com"), person("", "omar@example.com"), person("Doe, Jo", "jo@x.org")]);
    assert_eq!(wrong, ["nobody", "a@b", "@x.y", "a@@x.y"]);
}

#[test]
fn subjects_of_answers() {
    assert_eq!(reply_subject("Plan", "Re:"), "Re: Plan");
    assert_eq!(reply_subject("RE: Plan", "Re:"), "RE: Plan");
    assert_eq!(reply_subject("Re: Plan", "Fwd:"), "Fwd: Re: Plan");
    assert_eq!(reply_subject("é", "Re:"), "Re: é");
}

/// Before the message is handed over it surely isn't sent, and after, nobody knows.
#[test]
fn a_connection_lost_at_the_end_leaves_it_unclear() {
    let end = |answer| {
        let steps = [
            ("MAIL FROM:<me@gmail.com>", "250 OK\r\n"),
            ("RCPT TO:<a@example.com>", "250 OK\r\n"),
            ("DATA", "354 Go ahead\r\n"),
            ("x", answer),
        ];
        Smtp::new(script(&steps)).unwrap().send("me@gmail.com", &to(&["a@example.com"]), b"x")
    };
    assert_eq!(end("250 OK\r\n"), Ok(()));
    assert_eq!(end(""), Err(SendError::Unclear));
    assert_eq!(end("25"), Err(SendError::Unclear));
    assert!(matches!(end("451 Not now\r\n"), Err(SendError::Later(_))));
}
