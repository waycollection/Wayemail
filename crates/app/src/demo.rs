//! Made-up mail, to look at the window without anyone's own: `wayemail --demo`, in debug builds.

use wayemail_store::{Folder, Header, Store};

/// Two accounts' stores, or as many as `WAYEMAIL_ACCOUNTS` says.
pub fn stores() -> Vec<(String, std::path::PathBuf)> {
    let count = std::env::var("WAYEMAIL_ACCOUNTS").ok().and_then(|count| count.parse().ok()).unwrap_or(2);
    ["me@example.com", "work@example.com"].into_iter().take(count).map(|address| (address.into(), store(address))).collect()
}

fn store(address: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("wayemail-demo-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder for the demo");
    let file = folder.join(format!("{address}.db"));
    let mut store = Store::open(&file).expect("a store for the demo");
    let now = jiff::Timestamp::now().as_second();
    let hike = "Morning! We are taking the ridge trail, about four hours with a stop for lunch at the top.\n\nMeet at the north car park at 8:00. Bring water and a warm layer, it gets windy after the trees end. The map is attached, and so is the bus timetable if you would rather not drive.\n\nLina";
    // Sender, subject, text, hours ago, unread, starred, label.
    let mail = [
        ("Lina Haddad", "Saturday hike: the plan", hike, 1, true, true, "Travel"),
        ("Omar Saleh", "Contract draft, second round", "Two small changes in section 4, the rest is as we agreed.", 2, true, false, "Clients"),
        ("Maya Chen", "Re: Launch checklist", "Icons are done. I still need the final text for the store page.", 3, true, false, ""),
        ("City Library", "Two books are due Friday", "Renew online, or return them at any branch.", 5, true, false, ""),
        ("نور عزيز", "عشاء الأسبوع القادم؟", "الثلاثاء أو الأربعاء يناسبني. ذلك المكان الجديد بجانب النهر.", 7, true, false, ""),
        ("Northline Rail", "Your ticket to the coast", "Coach 4, seat 22. Show this code at the gate.", 26, false, true, "Travel"),
        ("Omar Saleh", "Invoice 118", "Attached is the invoice for November. Thanks again.", 28, false, false, "Clients/Invoices"),
        ("Tom Weaver", "Notes from Monday", "Short version: we ship the small one first.", 30, true, false, ""),
        ("Pine & Oak", "Your order is on its way", "Arrives Thursday between 9:00 and 13:00.", 50, false, false, ""),
        ("Weekly Kernel", "A subject that goes on for much longer than there is any room for in a list this narrow", "Scheduler fixes, a new driver, and a long thread about names.", 75, true, false, ""),
        ("", "", "", 9000, false, false, ""),
    ];
    let pdf = "\r\n--b\r\nContent-Type: application/pdf; name=\"ridge-trail.pdf\"\r\nContent-Disposition: attachment\r\n\r\n12345\r\n--b--\r\n";
    // The second account has less, at other times.
    let second = address.starts_with("work");
    for (at, (from, subject, text, hours, unread, starred, label)) in (1_u32..).zip(mail) {
        if second && at % 3 != 2 {
            continue;
        }
        let hours = hours + i64::from(second) * 3;
        let labels = [if from == "Pine & Oak" { "\\Important" } else { "\\Inbox" }, "\\Inbox", label];
        let header = |msgid: u32, date| Header {
            msgid: msgid.into(),
            thrid: at.into(),
            uid: msgid,
            subject: subject.into(),
            from_name: from.into(),
            from_address: "someone@example.com".into(),
            to: "me@example.com".into(),
            date,
            size: 100,
            seen: !unread,
            starred,
            labels: labels.iter().filter(|label| !label.is_empty()).map(|label| (*label).to_owned()).collect(),
            has_attachment: at == 1 || at == 7,
            recipients: vec![wayemail_store::Recipient { address: address.into(), ..Default::default() }],
            bulk: matches!(at, 4 | 6 | 9 | 10),
            unsubscribe: if matches!(at, 4 | 6 | 9 | 10) { "<https://example.com/u>".into() } else { String::new() },
            ..Default::default()
        };
        let raw = format!("MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{text}{}", if at == 1 { pdf } else { "\r\n--b--\r\n" });
        store.put_headers(Folder::AllMail, &[header(at, now - hours * 3600)]).expect("demo mail");
        store.put_body(at.into(), raw.as_bytes(), &wayemail_sync::snippet(text), text, "").expect("demo mail");
        let summary = match at {
            3 => "Needs the final text for the store page",
            4 => "Two library books are due back Friday",
            6 => "Train ticket: coach 4, seat 22",
            8 => "The small version ships first",
            9 => "Your parcel arrives Thursday, 9 to 13",
            10 => "Kernel 7.3: scheduler fixes and a new driver",
            _ => "",
        };
        if !summary.is_empty() {
            store.set_summary(at.into(), Some(summary)).expect("demo mail");
            store.set_deadline(at.into(), (at == 4).then_some(now + 3 * 86_400)).expect("demo mail");
        }
        if at == 1 {
            let written = |subject: &str| {
                let to = wayemail_send::Person { name: "Omar Saleh".into(), address: "someone@example.com".into() };
                wayemail_send::Composed { to: vec![to], subject: subject.into(), ..Default::default() }.to_content()
            };
            let mut out = |subject: &str, due: i64| store.send(b"", "me@example.com", &[], due, &written(subject), "").expect("demo mail");
            out("Happy new year", now + 9 * 86_400);
            let stuck = out("Invoice 119", now);
            store.stick(stuck, "someone@example.com: no such user").expect("demo mail");
        }
        let (priority, reason) = match at {
            1 => (0.95, "You wrote in this conversation"),
            2 => (0.85, "You often write to them"),
            _ => (0.3, ""),
        };
        store.set_priorities(&[(at.into(), priority, reason.into())]).expect("demo mail");
        if at == 1 {
            let mine = Header { from_name: "Me".into(), seen: true, starred: false, has_attachment: false, ..header(100, now - 90_000) };
            store.put_headers(Folder::AllMail, &[mine]).expect("demo mail");
            store.put_body(100, b"Subject: x\r\n\r\nSaturday looks clear. Which trail are we taking?", "Saturday looks clear. Which trail are we taking?", "", "").expect("demo mail");
        }
    }
    // Mail with looks of its own.
    for (msgid, from, subject, html) in [
        (200, "Exam Board", "Profile update", include_str!("../demo/newsletter.html")),
        (201, "Accounts", "Security alert", include_str!("../demo/alert.html")),
        (202, "Maya Chen", "Simple formatting", "<div dir=ltr>Hi!<div><br></div><div>I <b>really</b> like <i>this</i> one: <a href='https://example.com/a'>the plan</a>.</div><ul><li>First</li><li>Second</li></ul><blockquote style='margin:0 0 0 .8ex;border-left:1px solid #ccc;padding-left:1ex'>What you wrote before</blockquote></div>"),
    ] {
        let header = Header {
            msgid,
            thrid: msgid,
            uid: msgid as u32,
            subject: subject.into(),
            from_name: from.into(),
            from_address: "news@example.com".into(),
            to: "me@example.com".into(),
            date: now - 60 * msgid as i64,
            size: 100,
            labels: vec!["\\Inbox".into()],
            bulk: msgid != 202,
            ..Default::default()
        };
        store.put_headers(Folder::AllMail, &[header]).expect("demo mail");
        let raw = format!("Content-Type: text/html; charset=utf-8\r\n\r\n{html}");
        store.put_body(msgid, raw.as_bytes(), "A message with looks of its own", "", "").expect("demo mail");
    }
    if std::env::var_os("WAYEMAIL_COUNT").is_some() {
        let many = (1000..6000).map(|msgid| Header {
            msgid: msgid.into(),
            thrid: msgid.into(),
            uid: msgid,
            subject: format!("Message {msgid}"),
            date: now - i64::from(msgid) * 60,
            labels: vec!["\\Inbox".into()],
            ..Default::default()
        });
        store.put_headers(Folder::AllMail, &many.collect::<Vec<_>>()).expect("demo mail");
    }
    file
}
