-- User-defined enum types
CREATE TYPE order_status AS ENUM ('pending', 'confirmed', 'shipped', 'delivered', 'cancelled');
CREATE TYPE payment_method AS ENUM ('credit_card', 'debit_card', 'bank_transfer', 'crypto');
CREATE TYPE user_role AS ENUM ('admin', 'staff', 'customer');

CREATE TABLE customers (
  id    UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
  role  user_role   NOT NULL DEFAULT 'customer',
  email VARCHAR(320) NOT NULL UNIQUE
);

CREATE TABLE orders (
  id             BIGSERIAL      PRIMARY KEY,
  customer_id    UUID           NOT NULL REFERENCES customers(id),
  status         order_status   NOT NULL DEFAULT 'pending',
  payment_method payment_method NOT NULL,
  total          NUMERIC(12,2)  NOT NULL,
  created_at     TIMESTAMPTZ    NOT NULL DEFAULT now()
);
