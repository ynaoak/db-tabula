-- SERIAL / BIGSERIAL primary keys
CREATE TABLE products (
  id          SERIAL       PRIMARY KEY,
  name        TEXT         NOT NULL,
  price       NUMERIC(10,2) NOT NULL DEFAULT 0.00,
  stock       INTEGER      NOT NULL DEFAULT 0,
  created_at  TIMESTAMPTZ  NOT NULL DEFAULT now()
);

CREATE TABLE order_items (
  id          BIGSERIAL    PRIMARY KEY,
  product_id  INTEGER      NOT NULL,
  quantity    INTEGER      NOT NULL DEFAULT 1,
  unit_price  NUMERIC(10,2) NOT NULL
);
