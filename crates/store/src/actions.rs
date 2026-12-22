//! What was done here and isn't at Google yet.

use crate::{
    Action, Queued, Result, Store,
    messages::{change_server, id, show},
};
use rusqlite::{Connection, OptionalExtension as _, Row, params};

const COLUMNS: &str = "id, msgid, kind, turned_on, label";

fn read(row: &Row<'_>) -> Result<Option<Queued>> {
    let on: bool = row.get(3)?;
    let action = match row.get_ref(2)?.as_str()? {
        "archive" => Action::Archive,
        "inbox" => Action::Inbox,
        "delete" => Action::Delete,
        "spam" => Action::Spam,
        "star" => Action::Star(on),
        "read" => Action::Read(on),
        "label" => Action::Label(row.get(4)?, on),
        _ => return Ok(None),
    };
    Ok(Some(Queued { id: row.get(0)?, msgid: row.get::<_, i64>(1)?.cast_unsigned(), action }))
}

pub(crate) fn queued_for(db: &Connection, msgid: u64) -> Result<Vec<Queued>> {
    db.prepare_cached(&format!("SELECT {COLUMNS} FROM actions WHERE msgid = ?1 ORDER BY id"))?
        .query_map([id(msgid)], read)?
        .filter_map(Result::transpose)
        .collect()
}

impl Store {
    /// Does something to messages here, all or none, and keeps it to be sent from `due` on.
    /// Gives what [`undo`](Self::undo) needs.
    pub fn act(&mut self, actions: &[(u64, Action)], due: i64) -> Result<Vec<i64>> {
        let tx = self.db.transaction()?;
        let mut ids = Vec::with_capacity(actions.len());
        for (msgid, action) in actions {
            let (kind, on, label) = match action {
                Action::Archive => ("archive", true, ""),
                Action::Inbox => ("inbox", true, ""),
                Action::Delete => ("delete", true, ""),
                Action::Spam => ("spam", true, ""),
                Action::Star(on) => ("star", *on, ""),
                Action::Read(on) => ("read", *on, ""),
                Action::Label(label, on) => ("label", *on, label.as_str()),
            };
            tx.prepare_cached("INSERT INTO actions (msgid, kind, turned_on, label, due) VALUES (?1, ?2, ?3, ?4, ?5)")?
                .execute(params![id(*msgid), kind, on, label, due])?;
            ids.push(tx.last_insert_rowid());
            show(&tx, *msgid)?;
        }
        tx.commit()?;
        Ok(ids)
    }

    /// The actions to send by now, oldest first. One that waits holds back those after it on the
    /// same message, so that they stay in order.
    pub fn queued(&self, now: i64) -> Result<Vec<Queued>> {
        self.db
            .prepare_cached(&format!(
                "SELECT {COLUMNS} FROM actions a WHERE due <= ?1 AND NOT EXISTS
                     (SELECT 1 FROM actions b WHERE b.msgid = a.msgid AND b.id < a.id AND b.due > ?1)
                 ORDER BY id"
            ))?
            .query_map([now], read)?
            .filter_map(Result::transpose)
            .collect()
    }

    /// When the next waiting action is due.
    pub fn next_due(&self, now: i64) -> Result<Option<i64>> {
        self.db
            .prepare_cached("SELECT MIN(due) FROM actions WHERE due > ?1")?
            .query_row([now], |row| row.get(0))
    }

    /// Google did them.
    pub fn done(&mut self, actions: &[i64]) -> Result<()> {
        self.finish(actions, true).map(|_| ())
    }

    /// Back to how it was: Google wouldn't do it, or the user thought better of it. Says how many
    /// were still waiting.
    pub fn undo(&mut self, actions: &[i64]) -> Result<usize> {
        self.finish(actions, false)
    }

    fn finish(&mut self, actions: &[i64], worked: bool) -> Result<usize> {
        let tx = self.db.transaction()?;
        let mut waiting = 0;
        for action in actions {
            let queued = tx
                .prepare_cached(&format!("DELETE FROM actions WHERE id = ?1 RETURNING {COLUMNS}"))?
                .query_row([action], read)
                .optional()?
                .flatten();
            if let Some(queued) = queued {
                waiting += 1;
                if worked {
                    change_server(&tx, queued.msgid, &queued.action)?;
                }
                show(&tx, queued.msgid)?;
            }
        }
        tx.commit()?;
        Ok(waiting)
    }
}
