-- Multi-table schema with rich relationships (inventory system)
CREATE TYPE warehouse_region AS ENUM ('us-east', 'us-west', 'eu-west', 'ap-east');
CREATE TYPE movement_type    AS ENUM ('inbound', 'outbound', 'adjustment', 'transfer');

CREATE TABLE warehouses (
  id       SERIAL           PRIMARY KEY,
  name     VARCHAR(100)     NOT NULL UNIQUE,
  region   warehouse_region NOT NULL,
  address  TEXT
);

CREATE TABLE sku_definitions (
  id          BIGSERIAL    PRIMARY KEY,
  sku         VARCHAR(64)  NOT NULL UNIQUE,
  description TEXT,
  unit        VARCHAR(20)  NOT NULL DEFAULT 'piece',
  weight_g    INTEGER,
  volume_ml   INTEGER
);

CREATE TABLE inventory_levels (
  warehouse_id INTEGER   NOT NULL REFERENCES warehouses(id)       ON DELETE CASCADE,
  sku_id       BIGINT    NOT NULL REFERENCES sku_definitions(id)  ON DELETE CASCADE,
  quantity     INTEGER   NOT NULL DEFAULT 0,
  reorder_pt   INTEGER   NOT NULL DEFAULT 0,
  updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (warehouse_id, sku_id),
  CONSTRAINT chk_inv_quantity CHECK (quantity >= 0),
  CONSTRAINT chk_inv_reorder  CHECK (reorder_pt >= 0)
);

CREATE TABLE stock_movements (
  id            BIGSERIAL     PRIMARY KEY,
  warehouse_id  INTEGER       NOT NULL REFERENCES warehouses(id),
  sku_id        BIGINT        NOT NULL REFERENCES sku_definitions(id),
  movement_type movement_type NOT NULL,
  delta         INTEGER       NOT NULL,
  reference     TEXT,
  moved_at      TIMESTAMPTZ   NOT NULL DEFAULT now(),
  CONSTRAINT chk_movement_delta_nonzero CHECK (delta != 0)
);

CREATE INDEX idx_movements_warehouse_sku ON stock_movements (warehouse_id, sku_id);
CREATE INDEX idx_movements_moved_at      ON stock_movements (moved_at);
