//! What was done here and isn't at Google yet.

use crate::{
    Action, Queued, Result, Store,
    messages::{change_server, id, show},
};
use rusqlite::{Connection, OptionalExtension as _, Row, params};

fn read(row: &Row<'_>) -> Result<Option<Queued>> {
    let on: bool = row.get(3)?;
    let action = match row.get_ref(2)?.as_str()? {
        "archive" => Action::Archive,
        "delete" => Action::Delete,
        "star" => Action::Star(on),
        "read" => Action::Read(on),
        _ => return Ok(None),
    };
    Ok(Some(Queued { id: row.get(0)?, msgid: row.get::<_, i64>(1)?.cast_unsigned(), action }))
}

pub(crate) fn queued_for(db: &Connection, msgid: u64) -> Result<Vec<Queued>> {
    db.prepare_cached("SELECT id, msgid, kind, turned_on FROM actions WHERE msgid = ?1 ORDER BY id")?
        .query_map([id(msgid)], read)?
        .filter_map(Result::transpose)
        .collect()
}

impl Store {
    /// Does something to a message here, and keeps it to be sent.
    pub fn act(&mut self, msgid: u64, action: Action) -> Result<()> {
        let (kind, on) = match action {
            Action::Archive => ("archive", true),
            Action::Delete => ("delete", true),
            Action::Star(on) => ("star", on),
            Action::Read(on) => ("read", on),
        };
        let tx = self.db.transaction()?;
        tx.execute("INSERT INTO actions (msgid, kind, turned_on) VALUES (?1, ?2, ?3)", params![id(msgid), kind, on])?;
        show(&tx, msgid)?;
        tx.commit()
    }

    /// The actions to send, oldest first.
    pub fn queued(&self) -> Result<Vec<Queued>> {
        self.db
            .prepare_cached("SELECT id, msgid, kind, turned_on FROM actions ORDER BY id")?
            .query_map([], read)?
            .filter_map(Result::transpose)
            .collect()
    }

    /// Google did it.
    pub fn done(&mut self, action: i64) -> Result<()> {
        self.finish(action, true)
    }

    /// Google wouldn't do it: back to how it was.
    pub fn undo(&mut self, action: i64) -> Result<()> {
        self.finish(action, false)
    }

    fn finish(&mut self, action: i64, worked: bool) -> Result<()> {
        let tx = self.db.transaction()?;
        let queued = tx
            .query_row("DELETE FROM actions WHERE id = ?1 RETURNING id, msgid, kind, turned_on", [action], read)
            .optional()?
            .flatten();
        if let Some(queued) = queued {
            if worked {
                change_server(&tx, queued.msgid, queued.action)?;
            }
            show(&tx, queued.msgid)?;
        }
        tx.commit()
    }
}
