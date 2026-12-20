-- Various index types
CREATE TABLE articles (
  id          BIGSERIAL    PRIMARY KEY,
  slug        VARCHAR(200) NOT NULL UNIQUE,
  title       TEXT         NOT NULL,
  author_id   INTEGER      NOT NULL,
  status      VARCHAR(20)  NOT NULL DEFAULT 'draft',
  published_at TIMESTAMPTZ,
  body        TEXT
);

CREATE INDEX idx_articles_author  ON articles (author_id);
CREATE INDEX idx_articles_status  ON articles (status);
CREATE INDEX idx_articles_pub     ON articles (published_at) WHERE published_at IS NOT NULL;
