-- DEFAULT value expressions
CREATE TABLE sessions (
  id         UUID         PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id    UUID         NOT NULL,
  token      TEXT         NOT NULL DEFAULT encode(gen_random_bytes(32), 'hex'),
  ip_address TEXT,
  is_active  BOOLEAN      NOT NULL DEFAULT TRUE,
  expires_at TIMESTAMPTZ  NOT NULL DEFAULT (now() + INTERVAL '30 days'),
  created_at TIMESTAMPTZ  NOT NULL DEFAULT now()
);
