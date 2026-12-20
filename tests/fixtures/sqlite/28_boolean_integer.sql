CREATE TABLE feature_flags (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    enabled INTEGER NOT NULL DEFAULT 0,
    is_beta INTEGER NOT NULL DEFAULT 0,
    requires_auth INTEGER NOT NULL DEFAULT 1,
    CHECK (enabled IN (0, 1)),
    CHECK (is_beta IN (0, 1)),
    CHECK (requires_auth IN (0, 1))
);
