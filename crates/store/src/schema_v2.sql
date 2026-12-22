-- Spam and Trash have numbers of their own, so a message has a folder beside its number.
CREATE TABLE messages_new (
    msgid INTEGER PRIMARY KEY,
    thrid INTEGER NOT NULL,
    -- 0: All Mail. 1: Spam. 2: Trash. Where Google last said it is.
    folder INTEGER NOT NULL DEFAULT 0,
    -- Its number there. Nothing while Google renumbers, or until it's seen where it was moved.
    uid INTEGER,
    subject TEXT NOT NULL,
    from_name TEXT NOT NULL,
    from_address TEXT NOT NULL,
    to_whom TEXT NOT NULL,
    date INTEGER NOT NULL,
    size INTEGER NOT NULL,
    has_attachment INTEGER NOT NULL,
    snippet TEXT NOT NULL DEFAULT '',
    -- 0: not yet. 1: kept. 2: Google couldn't give it.
    has_body INTEGER NOT NULL DEFAULT 0,
    server_seen INTEGER NOT NULL,
    server_starred INTEGER NOT NULL,
    server_labels TEXT NOT NULL,
    seen INTEGER NOT NULL DEFAULT 0,
    starred INTEGER NOT NULL DEFAULT 0,
    UNIQUE (folder, uid)
);
INSERT INTO messages_new
    SELECT msgid, thrid, CASE server_trashed WHEN 1 THEN 2 ELSE 0 END,
        CASE server_trashed WHEN 1 THEN NULL ELSE uid END,
        subject, from_name, from_address, to_whom, date, size, has_attachment, snippet, has_body,
        server_seen, server_starred, server_labels, seen, starred
    FROM messages;
DROP TABLE messages;
ALTER TABLE messages_new RENAME TO messages;
CREATE INDEX messages_thread ON messages (thrid, date);
CREATE INDEX messages_bodies ON messages (has_body, date);
CREATE INDEX messages_unseen ON messages (msgid) WHERE seen = 0;

CREATE TABLE sync_new (
    folder INTEGER PRIMARY KEY,
    uidvalidity INTEGER NOT NULL,
    modseq INTEGER NOT NULL,
    highest_uid INTEGER NOT NULL,
    backfilled_to INTEGER
);
INSERT INTO sync_new SELECT 0, uidvalidity, modseq, highest_uid, backfilled_to FROM sync;
DROP TABLE sync;
ALTER TABLE sync_new RENAME TO sync;

-- Not sent before `due`: until then it can be undone as if it never was.
ALTER TABLE actions ADD COLUMN due INTEGER NOT NULL DEFAULT 0;
ALTER TABLE actions ADD COLUMN label TEXT NOT NULL DEFAULT '';

-- Out of the inbox until then. Only here: Gmail's own snoozing can't be reached from outside.
CREATE TABLE snoozed (thrid INTEGER PRIMARY KEY, until INTEGER NOT NULL);
