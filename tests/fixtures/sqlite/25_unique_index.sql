CREATE TABLE tokens (
    id INTEGER PRIMARY KEY,
    user_id INTEGER NOT NULL,
    token TEXT NOT NULL,
    device TEXT,
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE UNIQUE INDEX idx_tokens_token ON tokens (token);
CREATE UNIQUE INDEX idx_tokens_user_device ON tokens (user_id, device);
CREATE INDEX idx_tokens_user ON tokens (user_id);
