-- E-commerce schema
CREATE TYPE order_status AS ENUM ('pending', 'paid', 'shipped', 'delivered', 'refunded');

CREATE TABLE categories (
  id          SERIAL       PRIMARY KEY,
  parent_id   INTEGER      REFERENCES categories(id) ON DELETE SET NULL,
  name        VARCHAR(100) NOT NULL,
  slug        VARCHAR(120) NOT NULL UNIQUE
);

CREATE TABLE products (
  id           BIGSERIAL     PRIMARY KEY,
  category_id  INTEGER       REFERENCES categories(id) ON DELETE SET NULL,
  sku          VARCHAR(64)   NOT NULL UNIQUE,
  name         TEXT          NOT NULL,
  description  TEXT,
  price        NUMERIC(10,2) NOT NULL,
  weight_g     INTEGER,
  is_active    BOOLEAN       NOT NULL DEFAULT TRUE,
  created_at   TIMESTAMPTZ   NOT NULL DEFAULT now()
);

CREATE TABLE customers (
  id         UUID         PRIMARY KEY DEFAULT gen_random_uuid(),
  email      VARCHAR(320) NOT NULL UNIQUE,
  first_name VARCHAR(100),
  last_name  VARCHAR(100),
  created_at TIMESTAMPTZ  NOT NULL DEFAULT now()
);

CREATE TABLE orders (
  id          BIGSERIAL     PRIMARY KEY,
  customer_id UUID          NOT NULL REFERENCES customers(id),
  status      order_status  NOT NULL DEFAULT 'pending',
  total       NUMERIC(12,2) NOT NULL DEFAULT 0,
  placed_at   TIMESTAMPTZ   NOT NULL DEFAULT now(),
  shipped_at  TIMESTAMPTZ,
  CONSTRAINT chk_orders_total_nonneg CHECK (total >= 0)
);

CREATE TABLE order_lines (
  id          BIGSERIAL     PRIMARY KEY,
  order_id    BIGINT        NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
  product_id  BIGINT        NOT NULL REFERENCES products(id) ON DELETE RESTRICT,
  quantity    INTEGER       NOT NULL,
  unit_price  NUMERIC(10,2) NOT NULL,
  CONSTRAINT chk_ol_qty    CHECK (quantity > 0),
  CONSTRAINT chk_ol_price  CHECK (unit_price >= 0)
);
