CREATE TABLE messages (
    msgid INTEGER PRIMARY KEY,
    thrid INTEGER NOT NULL,
    -- In All Mail. Nothing while Google renumbers.
    uid INTEGER UNIQUE,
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
    -- What Google last said.
    server_seen INTEGER NOT NULL,
    server_starred INTEGER NOT NULL,
    server_labels TEXT NOT NULL,
    server_trashed INTEGER NOT NULL DEFAULT 0,
    -- What's shown: that, with the queued actions.
    seen INTEGER NOT NULL DEFAULT 0,
    starred INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX messages_thread ON messages (thrid, date);
CREATE INDEX messages_bodies ON messages (has_body, date);
CREATE INDEX messages_unseen ON messages (msgid) WHERE seen = 0;

-- Which views a message shows in: its labels, '\Starred', and '' for all mail.
CREATE TABLE views (
    label TEXT NOT NULL,
    msgid INTEGER NOT NULL,
    thrid INTEGER NOT NULL,
    date INTEGER NOT NULL,
    PRIMARY KEY (label, msgid)
) WITHOUT ROWID;
CREATE INDEX views_message ON views (msgid);
CREATE INDEX views_thread ON views (label, thrid, date);

-- Compressed with zstd.
CREATE TABLE bodies (msgid INTEGER PRIMARY KEY, raw BLOB NOT NULL);

CREATE TABLE actions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    msgid INTEGER NOT NULL,
    kind TEXT NOT NULL,
    turned_on INTEGER NOT NULL
);
CREATE INDEX actions_message ON actions (msgid);

CREATE TABLE sync (
    only_one INTEGER PRIMARY KEY CHECK (only_one = 1),
    uidvalidity INTEGER NOT NULL,
    modseq INTEGER NOT NULL,
    highest_uid INTEGER NOT NULL,
    backfilled_to INTEGER
);
