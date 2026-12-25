PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS notes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    owner_id INTEGER REFERENCES owners
);

CREATE TABLE settings (
    name TEXT PRIMARY KEY,
    value TEXT
) WITHOUT ROWID;

CREATE UNIQUE INDEX IF NOT EXISTS main.idx_notes_title ON notes (title) WHERE title <> '';

CREATE TRIGGER IF NOT EXISTS notes_touch AFTER UPDATE OF title ON notes
FOR EACH ROW WHEN NEW.id > 0
BEGIN
    UPDATE settings SET value = 'changed' WHERE name = 'state';
    DELETE FROM note_cache WHERE note_id = OLD.id;
END;

INSERT OR IGNORE INTO settings (name, value) VALUES ('state', 'new');

INSERT INTO settings (name, value) VALUES ('state', 'new')
ON CONFLICT (name) DO UPDATE SET value = excluded.value;

CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(title, body UNINDEXED, tokenize = 'porter');
