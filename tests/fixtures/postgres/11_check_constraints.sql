-- CHECK constraints
CREATE TABLE products (
  id        SERIAL        PRIMARY KEY,
  name      TEXT          NOT NULL,
  price     NUMERIC(10,2) NOT NULL,
  discount  NUMERIC(5,2)  NOT NULL DEFAULT 0,
  stock     INTEGER       NOT NULL DEFAULT 0,
  weight_kg NUMERIC(8,3),
  CONSTRAINT chk_price_positive      CHECK (price > 0),
  CONSTRAINT chk_discount_range      CHECK (discount >= 0 AND discount <= 100),
  CONSTRAINT chk_stock_nonneg        CHECK (stock >= 0),
  CONSTRAINT chk_weight_positive     CHECK (weight_kg IS NULL OR weight_kg > 0)
);
