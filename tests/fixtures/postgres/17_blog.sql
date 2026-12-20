-- Blog schema
CREATE TYPE post_status AS ENUM ('draft', 'review', 'published', 'archived');

CREATE TABLE authors (
  id         UUID         PRIMARY KEY DEFAULT gen_random_uuid(),
  username   VARCHAR(50)  NOT NULL UNIQUE,
  email      VARCHAR(320) NOT NULL UNIQUE,
  bio        TEXT,
  avatar_url TEXT,
  created_at TIMESTAMPTZ  NOT NULL DEFAULT now()
);

CREATE TABLE posts (
  id           BIGSERIAL    PRIMARY KEY,
  author_id    UUID         NOT NULL REFERENCES authors(id),
  title        TEXT         NOT NULL,
  slug         VARCHAR(300) NOT NULL UNIQUE,
  excerpt      TEXT,
  body         TEXT,
  status       post_status  NOT NULL DEFAULT 'draft',
  published_at TIMESTAMPTZ,
  created_at   TIMESTAMPTZ  NOT NULL DEFAULT now(),
  updated_at   TIMESTAMPTZ  NOT NULL DEFAULT now()
);

CREATE TABLE tags (
  id   SERIAL      PRIMARY KEY,
  name VARCHAR(80) NOT NULL UNIQUE,
  slug VARCHAR(100) NOT NULL UNIQUE
);

CREATE TABLE post_tags (
  post_id BIGINT  NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
  tag_id  INTEGER NOT NULL REFERENCES tags(id)  ON DELETE CASCADE,
  PRIMARY KEY (post_id, tag_id)
);

CREATE TABLE comments (
  id         BIGSERIAL   PRIMARY KEY,
  post_id    BIGINT      NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
  author_id  UUID        REFERENCES authors(id) ON DELETE SET NULL,
  guest_name VARCHAR(100),
  body       TEXT        NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
