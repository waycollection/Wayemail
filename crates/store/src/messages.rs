//! Reading and writing messages, and the views they show in.

use crate::{Action, Column, Filter, Folder, Header, Place, Recipient, Result, Sort, Store, SyncState, ThreadRow, View, actions};
use std::collections::HashMap;
use crate::search;
use rusqlite::{Connection, OptionalExtension as _, Row, params};

const INBOX: &str = "\\Inbox";
const STARRED: &str = "\\Starred";
const SENT: &str = "\\Sent";
const DRAFT: &str = "\\Draft";
// Not Gmail's: names of our own for the other views.
const SNOOZED: &str = "\\Wayemail.Snoozed";
const ARCHIVED: &str = "\\Wayemail.Archived";
const SPAM: &str = "\\Wayemail.Spam";
const TRASH: &str = "\\Wayemail.Trash";

fn number(folder: Folder) -> i64 {
    match folder {
        Folder::AllMail => 0,
        Folder::Spam => 1,
        Folder::Trash => 2,
    }
}

fn folder(number: i64) -> Folder {
    match number {
        1 => Folder::Spam,
        2 => Folder::Trash,
        _ => Folder::AllMail,
    }
}

impl View {
    /// What the view is called in the `views` table.
    pub(crate) fn label(&self) -> &str {
        match self {
            Self::Inbox => INBOX,
            Self::Starred => STARRED,
            Self::Important => "\\Important",
            Self::Sent => SENT,
            Self::Drafts => DRAFT,
            Self::AllMail => "",
            Self::Snoozed => SNOOZED,
            Self::Archived => ARCHIVED,
            Self::Spam => SPAM,
            Self::Trash => TRASH,
            Self::Label(name) => name,
        }
    }

    fn of(label: String) -> Self {
        [
            Self::Inbox,
            Self::Starred,
            Self::Snoozed,
            Self::Important,
            Self::Sent,
            Self::Drafts,
            Self::Archived,
            Self::AllMail,
            Self::Spam,
            Self::Trash,
        ]
            .into_iter()
            .find(|view| view.label() == label)
            .unwrap_or(Self::Label(label))
    }
}

/// SQLite's integers are signed: the same 64 bits, read the other way.
pub(crate) fn id(id: u64) -> i64 {
    id.cast_signed()
}

pub(crate) fn read_id(row: &Row<'_>, at: usize) -> Result<u64> {
    Ok(row.get::<_, i64>(at)?.cast_unsigned())
}

fn to_json(labels: &[String]) -> String {
    serde_json::to_string(labels).unwrap_or_default()
}

fn from_json(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

/// Works out what's shown of a message, from what Google said and the actions still queued.
pub(crate) fn show(db: &Connection, msgid: u64) -> Result<()> {
    let found = db
        .prepare_cached(
            "SELECT m.thrid, date, server_seen, server_starred, server_labels, folder, s.thrid IS NOT NULL
             FROM messages m LEFT JOIN snoozed s ON s.thrid = m.thrid WHERE msgid = ?1",
        )?
        .query_row([id(msgid)], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                Shown {
                    seen: row.get(2)?,
                    starred: row.get(3)?,
                    labels: from_json(&row.get::<_, String>(4)?),
                    folder: folder(row.get(5)?),
                },
                row.get::<_, bool>(6)?,
            ))
        })
        .optional()?;
    let Some((thrid, date, mut shown, snoozed)) = found else {
        return Ok(());
    };
    for queued in actions::queued_for(db, msgid)? {
        shown.apply(&queued.action);
    }
    db.prepare_cached("UPDATE messages SET seen = ?2, starred = ?3 WHERE msgid = ?1")?
        .execute(params![id(msgid), shown.seen, shown.starred])?;
    db.prepare_cached("DELETE FROM views WHERE msgid = ?1")?.execute([id(msgid)])?;
    let mut put = db.prepare_cached("INSERT OR IGNORE INTO views (label, msgid, thrid, date) VALUES (?1, ?2, ?3, ?4)")?;
    for label in shown.views(snoozed) {
        put.execute(params![label, id(msgid), thrid, date])?;
    }
    Ok(())
}

/// A message's state: Google's, or what's shown.
pub(crate) struct Shown {
    pub seen: bool,
    pub starred: bool,
    pub labels: Vec<String>,
    pub folder: Folder,
}

impl Shown {
    pub fn apply(&mut self, action: &Action) {
        match action {
            Action::Archive => self.labels.retain(|label| label != INBOX),
            Action::Inbox => {
                self.folder = Folder::AllMail;
                self.label(INBOX, true);
            }
            Action::Delete => self.folder = Folder::Trash,
            Action::Spam => self.folder = Folder::Spam,
            Action::Star(on) => self.starred = *on,
            Action::Read(on) => self.seen = *on,
            Action::Label(label, on) => self.label(label, *on),
        }
    }

    fn label(&mut self, name: &str, on: bool) {
        self.labels.retain(|label| label != name);
        if on {
            self.labels.push(name.into());
        }
    }

    /// The names of the views it shows in.
    fn views(&self, snoozed: bool) -> Vec<&str> {
        match self.folder {
            Folder::Spam => return vec![SPAM],
            Folder::Trash => return vec![TRASH],
            Folder::AllMail => {}
        }
        let has = |name: &str| self.labels.iter().any(|label| label == name);
        let mut views = vec![""];
        views.extend(self.labels.iter().map(String::as_str).filter(|label| *label != STARRED && !(snoozed && *label == INBOX)));
        if self.starred {
            views.push(STARRED);
        }
        if snoozed && has(INBOX) {
            views.push(SNOOZED);
        }
        if !has(INBOX) && !has(SENT) && !has(DRAFT) {
            views.push(ARCHIVED);
        }
        views
    }
}

/// Changes what Google is known to say about a message, once it did what was asked.
pub(crate) fn change_server(db: &Connection, msgid: u64, action: &Action) -> Result<()> {
    let found = db
        .prepare_cached("SELECT server_seen, server_starred, server_labels, folder, uid FROM messages WHERE msgid = ?1")?
        .query_row([id(msgid)], |row| {
            Ok((
                Shown {
                    seen: row.get(0)?,
                    starred: row.get(1)?,
                    labels: from_json(&row.get::<_, String>(2)?),
                    folder: folder(row.get(3)?),
                },
                row.get::<_, Option<u32>>(4)?,
            ))
        })
        .optional()?;
    let Some((mut state, uid)) = found else {
        return Ok(());
    };
    let before = state.folder;
    state.apply(action);
    // Moved, it has another number, which its new folder tells.
    let uid = uid.filter(|_| state.folder == before);
    db.prepare_cached(
        "UPDATE messages SET server_seen = ?2, server_starred = ?3, server_labels = ?4, folder = ?5, uid = ?6
         WHERE msgid = ?1",
    )?
    .execute(params![id(msgid), state.seen, state.starred, to_json(&state.labels), number(state.folder), uid])?;
    Ok(())
}

fn remove(db: &Connection, msgid: i64) -> Result<()> {
    for table in ["messages", "views", "bodies", "actions", "addresses"] {
        db.prepare_cached(&format!("DELETE FROM {table} WHERE msgid = ?1"))?.execute([msgid])?;
    }
    db.prepare_cached("DELETE FROM search WHERE rowid = ?1")?.execute([msgid])?;
    Ok(())
}

fn keep_addresses(db: &Connection, header: &Header) -> Result<()> {
    db.prepare_cached("DELETE FROM addresses WHERE msgid = ?1")?.execute([id(header.msgid)])?;
    let sent = header.labels.iter().any(|label| label == SENT);
    let from = (0, &header.from_address, &header.from_name);
    let to = header.recipients.iter().map(|to| (if to.copied { 2 } else { 1 }, &to.address, &to.name));
    let mut put = db.prepare_cached("INSERT INTO addresses (msgid, role, address, name, sent) VALUES (?1, ?2, ?3, ?4, ?5)")?;
    for (role, address, name) in std::iter::once(from).chain(to).filter(|(_, address, _)| !address.is_empty()) {
        put.execute(params![id(header.msgid), role, address, name, sent])?;
    }
    Ok(())
}

impl Store {
    /// Keeps what a folder has.
    pub fn put_headers(&mut self, folder: Folder, headers: &[Header]) -> Result<()> {
        let tx = self.db.transaction()?;
        for header in headers {
            // A number belongs to one message only, whatever was known before.
            tx.prepare_cached("UPDATE messages SET uid = NULL WHERE folder = ?1 AND uid = ?2 AND msgid <> ?3")?
                .execute(params![number(folder), header.uid, id(header.msgid)])?;
            tx.prepare_cached(
                "INSERT INTO messages (msgid, thrid, uid, subject, from_name, from_address, to_whom, date, size,
                     has_attachment, server_seen, server_starred, server_labels, folder,
                     message_id, refs, reply_to, bulk, unsubscribe)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)
                 ON CONFLICT (msgid) DO UPDATE SET thrid = ?2, uid = ?3, subject = ?4, from_name = ?5,
                     from_address = ?6, to_whom = ?7, date = ?8, size = ?9, has_attachment = ?10,
                     server_seen = ?11, server_starred = ?12, server_labels = ?13, folder = ?14,
                     message_id = ?15, refs = ?16, reply_to = ?17, bulk = ?18, unsubscribe = ?19,
                     has_body = CASE has_body WHEN 2 THEN 0 ELSE has_body END",
            )?
            .execute(params![
                id(header.msgid),
                id(header.thrid),
                header.uid,
                header.subject,
                header.from_name,
                header.from_address,
                header.to,
                header.date,
                header.size,
                header.has_attachment,
                header.seen,
                header.starred,
                to_json(&header.labels),
                number(folder),
                header.message_id,
                header.refs,
                header.reply_to,
                header.bulk,
                header.unsubscribe,
            ])?;
            keep_addresses(&tx, header)?;
            search::index_header(&tx, header)?;
            show(&tx, header.msgid)?;
        }
        tx.commit()
    }

    /// Keeps a message as it was sent, the first of its text for the list, and all of it and its
    /// attachments' names to be searched.
    pub fn put_body(&mut self, msgid: u64, raw: &[u8], snippet: &str, text: &str, attachments: &str) -> Result<()> {
        let packed = zstd::encode_all(raw, 3).map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))?;
        let tx = self.db.transaction()?;
        let known = tx.execute(
            "UPDATE messages SET snippet = ?2, has_body = 1 WHERE msgid = ?1",
            params![id(msgid), snippet],
        )?;
        if known > 0 {
            tx.execute("INSERT OR REPLACE INTO bodies (msgid, raw) VALUES (?1, ?2)", params![id(msgid), packed])?;
            search::index_body(&tx, msgid, text, attachments)?;
        }
        tx.commit()
    }

    /// Whether a message's body was asked for and couldn't be had.
    pub fn lacks_body(&self, msgid: u64) -> Result<bool> {
        self.db
            .prepare_cached("SELECT 1 FROM messages WHERE msgid = ?1 AND has_body = 2")?
            .exists([id(msgid)])
    }

    /// Google couldn't give a message's body: it isn't asked for again by itself.
    pub fn no_body(&mut self, msgid: u64) -> Result<()> {
        self.db.execute("UPDATE messages SET has_body = 2 WHERE msgid = ?1 AND has_body = 0", [id(msgid)])?;
        Ok(())
    }

    pub fn body(&self, msgid: u64) -> Result<Option<Vec<u8>>> {
        let packed: Option<Vec<u8>> = self
            .db
            .prepare_cached("SELECT raw FROM bodies WHERE msgid = ?1")?
            .query_row([id(msgid)], |row| row.get(0))
            .optional()?;
        packed
            .map(|packed| zstd::decode_all(packed.as_slice()))
            .transpose()
            .map_err(|error| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Blob, error.into()))
    }

    /// What Google says now of a message it had before.
    pub fn update_flags(&mut self, folder: Folder, uid: u32, seen: bool, starred: bool, labels: &[String]) -> Result<()> {
        let tx = self.db.transaction()?;
        let msgid = tx
            .prepare_cached(
                "UPDATE messages SET server_seen = ?2, server_starred = ?3, server_labels = ?4
                 WHERE uid = ?1 AND folder = ?5 RETURNING msgid",
            )?
            .query_row(params![uid, seen, starred, to_json(labels), number(folder)], |row| read_id(row, 0))
            .optional()?;
        if let Some(msgid) = msgid {
            show(&tx, msgid)?;
        }
        tx.commit()
    }

    /// Forgets messages that are gone from Google.
    pub fn remove_uids(&mut self, folder: Folder, uids: &[u32]) -> Result<()> {
        let tx = self.db.transaction()?;
        for uid in uids {
            let msgid = tx
                .prepare_cached("SELECT msgid FROM messages WHERE folder = ?1 AND uid = ?2")?
                .query_row(params![number(folder), uid], |row| row.get(0))
                .optional()?;
            if let Some(msgid) = msgid {
                remove(&tx, msgid)?;
            }
        }
        tx.commit()
    }

    /// What's in a folder by a number that isn't known: moved there, or renumbered.
    pub fn without_uid(&self, folder: Folder) -> Result<Vec<u64>> {
        self.db
            .prepare_cached("SELECT msgid FROM messages WHERE folder = ?1 AND uid IS NULL")?
            .query_map([number(folder)], |row| read_id(row, 0))?
            .collect()
    }

    /// Forgets messages.
    pub fn remove(&mut self, msgids: &[u64]) -> Result<()> {
        let tx = self.db.transaction()?;
        for msgid in msgids {
            remove(&tx, id(*msgid))?;
        }
        tx.commit()
    }

    /// Every message's number in a folder, lowest first.
    pub fn uids(&self, folder: Folder) -> Result<Vec<u32>> {
        self.db
            .prepare_cached("SELECT uid FROM messages WHERE folder = ?1 AND uid IS NOT NULL ORDER BY uid")?
            .query_map([number(folder)], |row| row.get(0))?
            .collect()
    }

    /// The threads of messages by their numbers in a folder, newest first.
    pub fn threads_of(&self, folder: Folder, uids: &[u32]) -> Result<Vec<Place>> {
        let mut places: Vec<Place> = Vec::new();
        for uid in uids {
            let found = self
                .db
                .prepare_cached("SELECT thrid, date FROM messages WHERE folder = ?1 AND uid = ?2")?
                .query_row(params![number(folder), uid], |row| Ok(Place { thrid: read_id(row, 0)?, date: row.get(1)?, text: String::new() }))
                .optional()?;
            if let Some(found) = found {
                match places.iter_mut().find(|place| place.thrid == found.thrid) {
                    Some(place) => place.date = place.date.max(found.date),
                    None => places.push(found),
                }
            }
        }
        places.sort_by_key(|place| std::cmp::Reverse(place.date));
        Ok(places)
    }

    /// Where Google has a message, if that's known.
    pub fn place_of(&self, msgid: u64) -> Result<Option<(Folder, u32)>> {
        self.db
            .prepare_cached("SELECT folder, uid FROM messages WHERE msgid = ?1 AND uid IS NOT NULL")?
            .query_row([id(msgid)], |row| Ok((folder(row.get(0)?), row.get(1)?)))
            .optional()
    }

    /// Messages from `since` on whose body isn't kept, newest first.
    pub fn missing_bodies(&self, since: i64, max_size: u32, limit: u32) -> Result<Vec<u64>> {
        self.db
            .prepare_cached(
                "SELECT msgid FROM messages
                 WHERE has_body = 0 AND date >= ?1 AND size <= ?2 AND uid IS NOT NULL
                     AND EXISTS (SELECT 1 FROM views v WHERE v.label = '' AND v.msgid = messages.msgid)
                 ORDER BY date DESC LIMIT ?3",
            )?
            .query_map(params![since, max_size, limit], |row| read_id(row, 0))?
            .collect()
    }

    /// The threads of a view, in order.
    pub fn thread_ids(&self, view: &View, sort: Sort) -> Result<Vec<u64>> {
        Ok(self.list(view, sort, Filter::Everything)?.into_iter().map(|place| place.thrid).collect())
    }

    /// The same, with what they're ordered by: to put several accounts' together.
    pub fn list(&self, view: &View, sort: Sort, filter: Filter) -> Result<Vec<Place>> {
        let way = if sort.descending { "DESC" } else { "ASC" };
        // A thread is a subscription's if its newest message here is.
        let kept = match filter {
            Filter::Everything => "1",
            Filter::NoSubscriptions => "bulk = 0",
            Filter::OnlySubscriptions => "bulk = 1",
            Filter::Unread => "unseen = 1",
        };
        // Where a query has one MAX, SQLite takes the other columns from that same row.
        let query = match (sort.by, filter) {
            (Column::Date, Filter::Everything) => format!(
                "SELECT thrid, MAX(date) AS newest, '' FROM views WHERE label = ?1
                 GROUP BY thrid ORDER BY newest {way}, thrid {way}"
            ),
            (by, _) => {
                let text = match by {
                    Column::From => "CASE from_name WHEN '' THEN from_address ELSE from_name END",
                    Column::Subject => "subject",
                    Column::Date => "''",
                };
                let order = match by {
                    Column::Date => format!("newest {way}, thrid {way}"),
                    _ => format!("text COLLATE NOCASE {way}, newest DESC"),
                };
                format!(
                    "SELECT thrid, newest, text FROM (
                         SELECT v.thrid AS thrid, MAX(v.date) AS newest, {text} AS text, m.bulk AS bulk,
                             EXISTS (SELECT 1 FROM messages u WHERE u.thrid = v.thrid AND u.seen = 0) AS unseen
                         FROM views v JOIN messages m ON m.msgid = v.msgid
                         WHERE v.label = ?1 GROUP BY v.thrid
                     ) WHERE {kept} ORDER BY {order}"
                )
            }
        };
        self.db
            .prepare_cached(&query)?
            .query_map([view.label()], |row| Ok(Place { thrid: read_id(row, 0)?, date: row.get(1)?, text: row.get(2)? }))?
            .collect()
    }

    /// The lines of the list for these threads. One that's gone meanwhile is left out.
    /// Of a thread, only what's in `folder` counts.
    pub fn rows(&self, folder: Folder, ids: &[u64]) -> Result<Vec<ThreadRow>> {
        let mut rows = Vec::with_capacity(ids.len());
        for &thrid in ids {
            let messages = self.messages(folder, thrid)?;
            let Some(newest) = messages.last() else {
                continue;
            };
            let only_sent = messages.iter().all(|message| message.labels.iter().any(|label| label == SENT));
            let mut names: Vec<&str> = Vec::new();
            for message in &messages {
                let name = match (only_sent, message.from_name.as_str()) {
                    (true, _) => &message.to,
                    (false, "") => &message.from_address,
                    (false, name) => name,
                };
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            // What's said of a thread is said of its newest message from someone else.
            let told = messages.iter().rev().find(|message| !message.labels.iter().any(|label| label == SENT)).unwrap_or(newest);
            let snippet = self
                .db
                .prepare_cached("SELECT snippet FROM messages WHERE msgid = ?1")?
                .query_row([id(newest.msgid)], |row| row.get(0))?;
            let (summary, deadline, priority, reason) = self
                .db
                .prepare_cached("SELECT summary, deadline, IFNULL(priority, 0), reason FROM messages WHERE msgid = ?1")?
                .query_row([id(told.msgid)], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
            rows.push(ThreadRow {
                thrid,
                subject: messages[0].subject.clone(),
                senders: format!("{}{}", if only_sent { "To: " } else { "" }, names.join(", ")),
                snippet,
                date: newest.date,
                unread: messages.iter().filter(|message| !message.seen).count() as u32,
                count: messages.len() as u32,
                starred: messages.iter().any(|message| message.starred),
                has_attachment: messages.iter().any(|message| message.has_attachment),
                bulk: newest.bulk,
                summary,
                deadline,
                priority,
                reason,
            });
        }
        Ok(rows)
    }

    /// A thread's messages in a folder, oldest first.
    pub fn messages(&self, folder: Folder, thrid: u64) -> Result<Vec<Header>> {
        let mut labels = self
            .db
            .prepare_cached("SELECT label FROM views WHERE msgid = ?1 AND label NOT IN ('', '\\Starred') AND label NOT LIKE '\\Wayemail.%' ORDER BY label")?;
        let mut recipients = self
            .db
            .prepare_cached("SELECT role, address, name FROM addresses WHERE msgid = ?1 AND role > 0 ORDER BY rowid")?;
        let view = match folder {
            Folder::AllMail => "",
            Folder::Spam => SPAM,
            Folder::Trash => TRASH,
        };
        self.db
            .prepare_cached(
                "SELECT m.msgid, m.thrid, IFNULL(uid, 0), subject, from_name, from_address, to_whom, m.date, size,
                     seen, starred, has_attachment, message_id, refs, reply_to, bulk, unsubscribe
                 FROM messages m JOIN views v ON v.label = ?2 AND v.msgid = m.msgid
                 WHERE m.thrid = ?1 ORDER BY m.date, m.msgid",
            )?
            .query_map(params![id(thrid), view], |row| {
                Ok(Header {
                    msgid: read_id(row, 0)?,
                    thrid: read_id(row, 1)?,
                    uid: row.get(2)?,
                    subject: row.get(3)?,
                    from_name: row.get(4)?,
                    from_address: row.get(5)?,
                    to: row.get(6)?,
                    date: row.get(7)?,
                    size: row.get(8)?,
                    seen: row.get(9)?,
                    starred: row.get(10)?,
                    has_attachment: row.get(11)?,
                    message_id: row.get(12)?,
                    refs: row.get(13)?,
                    reply_to: row.get(14)?,
                    bulk: row.get(15)?,
                    unsubscribe: row.get(16)?,
                    recipients: recipients
                        .query_map([row.get::<_, i64>(0)?], |row| {
                            Ok(Recipient { copied: row.get::<_, i64>(0)? == 2, address: row.get(1)?, name: row.get(2)? })
                        })?
                        .collect::<Result<_>>()?,
                    labels: labels.query_map([row.get::<_, i64>(0)?], |row| row.get(0))?.collect::<Result<_>>()?,
                })
            })?
            .collect()
    }

    /// How many threads of a view have something unread in it.
    pub fn unread(&self, view: &View) -> Result<u32> {
        self.db
            .prepare_cached(
                "SELECT COUNT(DISTINCT v.thrid) FROM messages m JOIN views v ON v.msgid = m.msgid
                 WHERE m.seen = 0 AND v.label = ?1",
            )?
            .query_row([view.label()], |row| row.get(0))
    }

    /// The same for every view that has any.
    pub fn unread_by_view(&self) -> Result<HashMap<View, u32>> {
        self.db
            .prepare_cached(
                "SELECT v.label, COUNT(DISTINCT v.thrid) FROM messages m JOIN views v ON v.msgid = m.msgid
                 WHERE m.seen = 0 GROUP BY v.label",
            )?
            .query_map([], |row| Ok((View::of(row.get(0)?), row.get(1)?)))?
            .collect()
    }

    /// The user's own labels.
    pub fn labels(&self) -> Result<Vec<String>> {
        self.db
            .prepare_cached(
                "SELECT DISTINCT label FROM views WHERE label <> '' AND label NOT LIKE '\\%'
                 ORDER BY label COLLATE NOCASE",
            )?
            .query_map([], |row| row.get(0))?
            .collect()
    }

    pub fn state(&self, folder: Folder) -> Result<Option<SyncState>> {
        self.db
            .prepare_cached("SELECT uidvalidity, modseq, highest_uid, backfilled_to FROM sync WHERE folder = ?1")?
            .query_row([number(folder)], |row| {
                Ok(SyncState {
                    uidvalidity: row.get(0)?,
                    modseq: read_id(row, 1)?,
                    highest_uid: row.get(2)?,
                    backfilled_to: row.get(3)?,
                })
            })
            .optional()
    }

    pub fn set_state(&mut self, folder: Folder, state: &SyncState) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO sync (folder, uidvalidity, modseq, highest_uid, backfilled_to)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![number(folder), state.uidvalidity, id(state.modseq), state.highest_uid, state.backfilled_to],
        )?;
        Ok(())
    }

    /// Google renumbered a folder: numbers are forgotten, mail and its bodies aren't.
    pub fn forget_uids(&mut self, folder: Folder) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("UPDATE messages SET uid = NULL WHERE folder = ?1", [number(folder)])?;
        tx.execute("DELETE FROM sync WHERE folder = ?1", [number(folder)])?;
        tx.commit()
    }

    /// Takes a thread out of the inbox until a time, or with nothing, back in.
    pub fn snooze(&mut self, thrid: u64, until: Option<i64>) -> Result<()> {
        let tx = self.db.transaction()?;
        match until {
            Some(until) => tx.execute("INSERT OR REPLACE INTO snoozed (thrid, until) VALUES (?1, ?2)", params![id(thrid), until])?,
            None => tx.execute("DELETE FROM snoozed WHERE thrid = ?1", [id(thrid)])?,
        };
        let messages: Vec<i64> = tx
            .prepare_cached("SELECT msgid FROM messages WHERE thrid = ?1")?
            .query_map([id(thrid)], |row| row.get(0))?
            .collect::<Result<_>>()?;
        for msgid in messages {
            show(&tx, msgid.cast_unsigned())?;
        }
        tx.commit()
    }

    /// The threads whose time has come.
    pub fn snoozed_until(&self, now: i64) -> Result<Vec<u64>> {
        self.db
            .prepare_cached("SELECT thrid FROM snoozed WHERE until <= ?1")?
            .query_map([now], |row| read_id(row, 0))?
            .collect()
    }
}
