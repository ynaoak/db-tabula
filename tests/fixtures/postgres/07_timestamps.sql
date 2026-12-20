-- Timestamp / date / time columns in various forms
CREATE TABLE events (
  id           BIGSERIAL    PRIMARY KEY,
  title        TEXT         NOT NULL,
  starts_at    TIMESTAMPTZ  NOT NULL,
  ends_at      TIMESTAMPTZ,
  all_day      BOOLEAN      NOT NULL DEFAULT FALSE,
  local_date   DATE,
  local_time   TIME,
  duration_sec INTEGER,
  created_at   TIMESTAMPTZ  NOT NULL DEFAULT now(),
  updated_at   TIMESTAMPTZ  NOT NULL DEFAULT now()
);
