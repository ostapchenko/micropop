-- Everything in History, whatever its kind. Numbers are never used again, so that a late save
-- cannot reach another entry. Times are in milliseconds since 1970.
CREATE TABLE history_entries (
    id INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
    kind TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    active_at INTEGER NOT NULL
);
CREATE INDEX history_entries_by_time ON history_entries (active_at, id);
CREATE INDEX history_entries_by_kind ON history_entries (kind, active_at, id);

CREATE TABLE history_dictations (
    entry_id INTEGER PRIMARY KEY NOT NULL REFERENCES history_entries (id) ON DELETE CASCADE,
    status TEXT NOT NULL,
    text TEXT NOT NULL
);

-- A prompt as it was when it was used.
CREATE TABLE history_prompts (
    entry_id INTEGER PRIMARY KEY NOT NULL REFERENCES history_entries (id) ON DELETE CASCADE,
    prompt_id TEXT NOT NULL,
    title TEXT NOT NULL,
    instructions TEXT NOT NULL
);

CREATE TABLE history_messages (
    entry_id INTEGER NOT NULL REFERENCES history_prompts (entry_id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    role TEXT NOT NULL,
    text TEXT NOT NULL,
    complete BOOLEAN NOT NULL,
    PRIMARY KEY (entry_id, position)
);

CREATE TABLE history_translations (
    entry_id INTEGER PRIMARY KEY NOT NULL REFERENCES history_entries (id) ON DELETE CASCADE,
    from_language TEXT,
    to_language TEXT NOT NULL,
    text TEXT NOT NULL,
    result TEXT NOT NULL
);

-- The prompts to choose from.
CREATE TABLE prompts (
    id TEXT PRIMARY KEY NOT NULL,
    position INTEGER NOT NULL,
    name TEXT NOT NULL,
    instructions TEXT NOT NULL,
    shortcut TEXT
);

CREATE TABLE settings (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
