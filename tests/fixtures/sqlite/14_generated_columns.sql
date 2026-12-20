CREATE TABLE prices (
    id INTEGER PRIMARY KEY,
    amount REAL NOT NULL,
    tax_rate REAL NOT NULL DEFAULT 0.1,
    total REAL GENERATED ALWAYS AS (amount * (1 + tax_rate)) VIRTUAL
);
