-- What answering, sorting and searching need to know of a message.
ALTER TABLE messages ADD COLUMN message_id TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN refs TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN reply_to TEXT NOT NULL DEFAULT '';
-- Sent to many at once: a newsletter, a list, a machine's.
ALTER TABLE messages ADD COLUMN bulk INTEGER NOT NULL DEFAULT 0;
-- Where to ask to get no more of it.
ALTER TABLE messages ADD COLUMN unsubscribe TEXT NOT NULL DEFAULT '';
-- 0: not yet, 1: its text can be searched.
ALTER TABLE messages ADD COLUMN indexed INTEGER NOT NULL DEFAULT 0;
-- One line about it, by the model that runs here. 0: not yet, 1: done, 2: nothing came of it.
ALTER TABLE messages ADD COLUMN summary TEXT NOT NULL DEFAULT '';
ALTER TABLE messages ADD COLUMN summarized INTEGER NOT NULL DEFAULT 0;
ALTER TABLE messages ADD COLUMN deadline INTEGER;
-- How likely it matters, from 0 to 1, and why. Nothing: not worked out yet.
ALTER TABLE messages ADD COLUMN priority REAL;
ALTER TABLE messages ADD COLUMN reason TEXT NOT NULL DEFAULT '';
CREATE INDEX messages_unsummarized ON messages (summarized, date);

-- Who a message is from (0), to (1) and copied to (2).
CREATE TABLE addresses (
    msgid INTEGER NOT NULL,
    role INTEGER NOT NULL,
    address TEXT NOT NULL COLLATE NOCASE,
    name TEXT NOT NULL,
    -- By the user.
    sent INTEGER NOT NULL
);
CREATE INDEX addresses_message ON addresses (msgid);
CREATE INDEX addresses_address ON addresses (address, sent);

-- What the user does with a sender's mail.
CREATE TABLE habits (
    address TEXT PRIMARY KEY COLLATE NOCASE,
    opened INTEGER NOT NULL DEFAULT 0,
    starred INTEGER NOT NULL DEFAULT 0,
    replied INTEGER NOT NULL DEFAULT 0,
    archived_unread INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

CREATE VIRTUAL TABLE search USING fts5 (
    subject, sender, recipients, body, attachments,
    content = '', contentless_delete = 1, tokenize = 'unicode61 remove_diacritics 2'
);

-- What's being written, as the composer keeps it.
CREATE TABLE drafts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    content TEXT NOT NULL,
    updated INTEGER NOT NULL,
    -- Its copy at Gmail, once there is one, and whether that's behind.
    uid INTEGER,
    uidvalidity INTEGER,
    synced INTEGER NOT NULL DEFAULT 0
);

-- What's to be sent, whole, from `due` on.
CREATE TABLE outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    raw BLOB NOT NULL,
    sender TEXT NOT NULL,
    recipients TEXT NOT NULL,
    due INTEGER NOT NULL,
    -- What it was written as, to go on with if it's called back.
    content TEXT NOT NULL,
    problem TEXT NOT NULL DEFAULT '',
    -- What it's found by in Sent, if it isn't clear whether it was sent.
    message_id TEXT NOT NULL,
    -- 0 waits for its time, 1 is handed over (and may be sent), 2 waits for the user.
    state INTEGER NOT NULL DEFAULT 0,
    -- When it was handed over last.
    tried INTEGER NOT NULL DEFAULT 0
);

-- Copies of drafts at Gmail, to be taken away there.
CREATE TABLE stale_copies (uidvalidity INTEGER NOT NULL, uid INTEGER NOT NULL, PRIMARY KEY (uidvalidity, uid)) WITHOUT ROWID;

-- Everything's asked for once more, for what's new above. Bodies stay.
UPDATE sync SET backfilled_to = highest_uid + 1;
