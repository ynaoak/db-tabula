-- Comprehensive named constraints
CREATE TABLE invoices (
  id             BIGSERIAL     PRIMARY KEY,
  invoice_number VARCHAR(32)   NOT NULL,
  customer_id    UUID          NOT NULL,
  subtotal       NUMERIC(12,2) NOT NULL,
  tax_rate       NUMERIC(5,4)  NOT NULL DEFAULT 0.10,
  total          NUMERIC(12,2) NOT NULL,
  issued_date    DATE          NOT NULL,
  due_date       DATE          NOT NULL,
  CONSTRAINT uq_invoice_number          UNIQUE (invoice_number),
  CONSTRAINT chk_invoice_subtotal       CHECK  (subtotal >= 0),
  CONSTRAINT chk_invoice_tax_rate       CHECK  (tax_rate >= 0 AND tax_rate <= 1),
  CONSTRAINT chk_invoice_total          CHECK  (total >= 0),
  CONSTRAINT chk_invoice_due_after_issue CHECK (due_date >= issued_date)
);
