CREATE TABLE invoices (
    id INTEGER PRIMARY KEY,
    subtotal REAL NOT NULL,
    tax_rate REAL NOT NULL DEFAULT 0.08,
    discount REAL NOT NULL DEFAULT 0.0,
    tax_amount REAL GENERATED ALWAYS AS (subtotal * tax_rate) STORED,
    total REAL GENERATED ALWAYS AS (subtotal + (subtotal * tax_rate) - discount) STORED
);
