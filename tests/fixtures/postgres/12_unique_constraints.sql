-- Various UNIQUE constraint forms
CREATE TABLE users (
  id         UUID         PRIMARY KEY DEFAULT gen_random_uuid(),
  username   VARCHAR(50)  NOT NULL,
  email      VARCHAR(320) NOT NULL,
  phone      VARCHAR(20),
  CONSTRAINT uq_users_username UNIQUE (username),
  CONSTRAINT uq_users_email    UNIQUE (email)
);

CREATE TABLE organization_members (
  org_id    UUID NOT NULL,
  user_id   UUID NOT NULL,
  joined_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT uq_org_member UNIQUE (org_id, user_id)
);
