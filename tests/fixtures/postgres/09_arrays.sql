-- PostgreSQL array columns
CREATE TABLE posts (
  id         BIGSERIAL    PRIMARY KEY,
  title      TEXT         NOT NULL,
  tags       TEXT[]       DEFAULT '{}',
  scores     INTEGER[],
  created_at TIMESTAMPTZ  NOT NULL DEFAULT now()
);
