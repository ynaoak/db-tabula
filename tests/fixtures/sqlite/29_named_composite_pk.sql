CREATE TABLE votes (
    user_id INTEGER NOT NULL,
    post_id INTEGER NOT NULL,
    vote INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL DEFAULT (datetime('now')),
    CONSTRAINT pk_votes PRIMARY KEY (user_id, post_id),
    CONSTRAINT chk_vote_value CHECK (vote IN (-1, 1))
);
