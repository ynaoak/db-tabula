-- Basic column types round-trip
CREATE TABLE type_showcase (
  col_smallint    SMALLINT,
  col_int         INTEGER,
  col_bigint      BIGINT,
  col_real        REAL,
  col_double      DOUBLE PRECISION,
  col_numeric     NUMERIC(10, 2),
  col_bool        BOOLEAN,
  col_text        TEXT,
  col_varchar     VARCHAR(255),
  col_char        CHAR(10),
  col_date        DATE,
  col_timestamp   TIMESTAMP,
  col_timestamptz TIMESTAMPTZ,
  col_json        JSON,
  col_jsonb       JSONB,
  col_uuid        UUID,
  col_bytea       BYTEA
);
