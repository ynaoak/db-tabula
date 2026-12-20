CREATE TABLE entities (
    id INTEGER PRIMARY KEY,
    type TEXT NOT NULL,
    CONSTRAINT uq_entities_type UNIQUE (type)
);

CREATE TABLE users (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL
);

CREATE TABLE audit_log (
    id INTEGER PRIMARY KEY,
    entity_id INTEGER NOT NULL,
    entity_type TEXT NOT NULL,
    user_id INTEGER,
    action TEXT NOT NULL,
    old_data TEXT,
    new_data TEXT,
    ip_address TEXT,
    logged_at TEXT NOT NULL DEFAULT (datetime('now')),
    CONSTRAINT fk_audit_entity FOREIGN KEY (entity_id) REFERENCES entities(id),
    CONSTRAINT fk_audit_user FOREIGN KEY (user_id) REFERENCES users(id) ON DELETE SET NULL,
    CONSTRAINT chk_audit_action CHECK (action IN ('INSERT', 'UPDATE', 'DELETE'))
);

CREATE INDEX idx_audit_entity ON audit_log (entity_id, entity_type);
CREATE INDEX idx_audit_user ON audit_log (user_id);
CREATE INDEX idx_audit_logged ON audit_log (logged_at);
