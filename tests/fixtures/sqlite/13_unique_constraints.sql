CREATE TABLE companies (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    tax_id TEXT,
    registration_number TEXT,
    UNIQUE (tax_id),
    UNIQUE (registration_number)
);
