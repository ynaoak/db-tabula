CREATE TABLE attachments (
    id INTEGER PRIMARY KEY,
    filename TEXT NOT NULL,
    content BLOB,
    size INTEGER NOT NULL DEFAULT 0
);
