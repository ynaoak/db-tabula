/**
 * Built-in schema templates.
 *
 * Each template carries a name, description, category tag, dialect, and the
 * DDL text to load. Loading a template replaces the current input SQL and
 * triggers a parse — the same path as typing or importing.
 */
import type { Dialect } from "@db-tabula/shared-types";

export interface SchemaTemplate {
  id: string;
  name: string;
  description: string;
  category: "auth" | "blog" | "ecommerce" | "task" | "analytics" | "social" | "saas";
  dialect: Dialect;
  sql: string;
}

export const TEMPLATES: SchemaTemplate[] = [
  // ── Auth / Users ──────────────────────────────────────────────────────
  {
    id: "auth-users",
    name: "User Auth",
    description: "Users, sessions, OAuth accounts, and email verifications",
    category: "auth",
    dialect: "postgres",
    sql: `-- User authentication schema
CREATE TABLE users (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  email       VARCHAR(255) NOT NULL UNIQUE,
  username    VARCHAR(64)  NOT NULL UNIQUE,
  password_hash TEXT,
  display_name  VARCHAR(128),
  avatar_url    TEXT,
  email_verified_at TIMESTAMPTZ,
  created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE sessions (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  token_hash TEXT NOT NULL UNIQUE,
  user_agent TEXT,
  ip_address INET,
  expires_at TIMESTAMPTZ NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE oauth_accounts (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id     UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  provider    VARCHAR(32)  NOT NULL,
  provider_id VARCHAR(256) NOT NULL,
  access_token  TEXT,
  refresh_token TEXT,
  expires_at    TIMESTAMPTZ,
  created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  UNIQUE (provider, provider_id)
);

CREATE TABLE email_verifications (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  token      TEXT NOT NULL UNIQUE,
  expires_at TIMESTAMPTZ NOT NULL,
  used_at    TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE password_resets (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  token_hash TEXT NOT NULL UNIQUE,
  expires_at TIMESTAMPTZ NOT NULL,
  used_at    TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
`,
  },

  // ── Blog ──────────────────────────────────────────────────────────────
  {
    id: "blog",
    name: "Blog / CMS",
    description: "Posts, categories, tags, comments, and authors",
    category: "blog",
    dialect: "postgres",
    sql: `-- Blog / CMS schema
CREATE TABLE authors (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  email       VARCHAR(255) NOT NULL UNIQUE,
  name        VARCHAR(128) NOT NULL,
  bio         TEXT,
  avatar_url  TEXT,
  created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE categories (
  id          SERIAL PRIMARY KEY,
  slug        VARCHAR(128) NOT NULL UNIQUE,
  name        VARCHAR(128) NOT NULL,
  description TEXT,
  parent_id   INT REFERENCES categories(id)
);

CREATE TABLE posts (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  author_id    UUID NOT NULL REFERENCES authors(id),
  category_id  INT  REFERENCES categories(id),
  slug         VARCHAR(256) NOT NULL UNIQUE,
  title        VARCHAR(512) NOT NULL,
  excerpt      TEXT,
  body         TEXT NOT NULL,
  cover_url    TEXT,
  status       VARCHAR(16) NOT NULL DEFAULT 'draft' CHECK (status IN ('draft','published','archived')),
  published_at TIMESTAMPTZ,
  created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE tags (
  id   SERIAL PRIMARY KEY,
  slug VARCHAR(64) NOT NULL UNIQUE,
  name VARCHAR(64) NOT NULL
);

CREATE TABLE post_tags (
  post_id UUID NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
  tag_id  INT  NOT NULL REFERENCES tags(id)  ON DELETE CASCADE,
  PRIMARY KEY (post_id, tag_id)
);

CREATE TABLE comments (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  post_id    UUID NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
  author_id  UUID REFERENCES authors(id),
  guest_name VARCHAR(128),
  guest_email VARCHAR(255),
  body       TEXT NOT NULL,
  approved   BOOLEAN NOT NULL DEFAULT FALSE,
  parent_id  UUID REFERENCES comments(id),
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
`,
  },

  // ── E-Commerce ────────────────────────────────────────────────────────
  {
    id: "ecommerce",
    name: "E-Commerce",
    description: "Products, inventory, orders, carts, and payments",
    category: "ecommerce",
    dialect: "postgres",
    sql: `-- E-Commerce schema
CREATE TABLE customers (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  email      VARCHAR(255) NOT NULL UNIQUE,
  first_name VARCHAR(64),
  last_name  VARCHAR(64),
  phone      VARCHAR(32),
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE addresses (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  customer_id UUID NOT NULL REFERENCES customers(id) ON DELETE CASCADE,
  label       VARCHAR(32),
  line1       VARCHAR(256) NOT NULL,
  line2       VARCHAR(256),
  city        VARCHAR(128) NOT NULL,
  state       VARCHAR(64),
  postal_code VARCHAR(16) NOT NULL,
  country     CHAR(2) NOT NULL
);

CREATE TABLE categories (
  id        SERIAL PRIMARY KEY,
  slug      VARCHAR(128) NOT NULL UNIQUE,
  name      VARCHAR(128) NOT NULL,
  parent_id INT REFERENCES categories(id)
);

CREATE TABLE products (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  category_id INT REFERENCES categories(id),
  sku         VARCHAR(128) NOT NULL UNIQUE,
  name        VARCHAR(256) NOT NULL,
  description TEXT,
  price_cents  INT NOT NULL CHECK (price_cents >= 0),
  currency     CHAR(3) NOT NULL DEFAULT 'USD',
  active       BOOLEAN NOT NULL DEFAULT TRUE,
  created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE product_variants (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  product_id  UUID NOT NULL REFERENCES products(id) ON DELETE CASCADE,
  sku         VARCHAR(128) NOT NULL UNIQUE,
  options     JSONB NOT NULL DEFAULT '{}',
  price_cents INT,
  stock_qty   INT NOT NULL DEFAULT 0
);

CREATE TABLE carts (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  customer_id UUID REFERENCES customers(id) ON DELETE SET NULL,
  session_id  VARCHAR(128),
  created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE cart_items (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  cart_id    UUID NOT NULL REFERENCES carts(id) ON DELETE CASCADE,
  variant_id UUID NOT NULL REFERENCES product_variants(id),
  quantity   INT  NOT NULL CHECK (quantity > 0)
);

CREATE TABLE orders (
  id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  customer_id   UUID REFERENCES customers(id),
  address_id    UUID REFERENCES addresses(id),
  status        VARCHAR(32) NOT NULL DEFAULT 'pending'
                  CHECK (status IN ('pending','confirmed','shipped','delivered','cancelled')),
  subtotal_cents INT NOT NULL,
  tax_cents      INT NOT NULL DEFAULT 0,
  shipping_cents INT NOT NULL DEFAULT 0,
  total_cents    INT NOT NULL,
  created_at     TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at     TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE order_items (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  order_id    UUID NOT NULL REFERENCES orders(id) ON DELETE CASCADE,
  variant_id  UUID NOT NULL REFERENCES product_variants(id),
  quantity    INT  NOT NULL CHECK (quantity > 0),
  unit_price_cents INT NOT NULL
);

CREATE TABLE payments (
  id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  order_id        UUID NOT NULL REFERENCES orders(id),
  provider        VARCHAR(32) NOT NULL,
  provider_ref    VARCHAR(256),
  amount_cents    INT NOT NULL,
  currency        CHAR(3) NOT NULL DEFAULT 'USD',
  status          VARCHAR(32) NOT NULL DEFAULT 'pending'
                    CHECK (status IN ('pending','succeeded','failed','refunded')),
  created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
`,
  },

  // ── Task / Project Management ─────────────────────────────────────────
  {
    id: "task-manager",
    name: "Task Manager",
    description: "Projects, tasks, assignees, labels, and comments",
    category: "task",
    dialect: "postgres",
    sql: `-- Task / Project Management schema
CREATE TABLE workspaces (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  slug       VARCHAR(64) NOT NULL UNIQUE,
  name       VARCHAR(128) NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE members (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  email        VARCHAR(255) NOT NULL,
  display_name VARCHAR(128) NOT NULL,
  role         VARCHAR(16) NOT NULL DEFAULT 'member'
                 CHECK (role IN ('owner','admin','member','viewer')),
  created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  UNIQUE (workspace_id, email)
);

CREATE TABLE projects (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  workspace_id UUID NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
  key          VARCHAR(8) NOT NULL,
  name         VARCHAR(128) NOT NULL,
  description  TEXT,
  archived     BOOLEAN NOT NULL DEFAULT FALSE,
  created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  UNIQUE (workspace_id, key)
);

CREATE TABLE labels (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  project_id UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  name       VARCHAR(64) NOT NULL,
  color      CHAR(7) NOT NULL DEFAULT '#6366f1',
  UNIQUE (project_id, name)
);

CREATE TABLE tasks (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  project_id   UUID NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  number       INT  NOT NULL,
  title        VARCHAR(512) NOT NULL,
  description  TEXT,
  status       VARCHAR(32) NOT NULL DEFAULT 'todo'
                 CHECK (status IN ('backlog','todo','in_progress','in_review','done','cancelled')),
  priority     SMALLINT NOT NULL DEFAULT 2 CHECK (priority BETWEEN 0 AND 4),
  assignee_id  UUID REFERENCES members(id),
  due_date     DATE,
  created_by   UUID NOT NULL REFERENCES members(id),
  created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  UNIQUE (project_id, number)
);

CREATE TABLE task_labels (
  task_id  UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  label_id UUID NOT NULL REFERENCES labels(id) ON DELETE CASCADE,
  PRIMARY KEY (task_id, label_id)
);

CREATE TABLE task_comments (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  task_id    UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  author_id  UUID NOT NULL REFERENCES members(id),
  body       TEXT NOT NULL,
  edited_at  TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE task_attachments (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  task_id    UUID NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  filename   VARCHAR(256) NOT NULL,
  url        TEXT NOT NULL,
  size_bytes BIGINT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
`,
  },

  // ── Analytics / Event Tracking ────────────────────────────────────────
  {
    id: "analytics",
    name: "Analytics / Events",
    description: "Event ingestion, sessions, properties, and funnel steps",
    category: "analytics",
    dialect: "postgres",
    sql: `-- Analytics / Event tracking schema
CREATE TABLE apps (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  api_key    TEXT NOT NULL UNIQUE,
  name       VARCHAR(128) NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE users (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  app_id       UUID NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
  anonymous_id VARCHAR(128),
  user_id      VARCHAR(256),
  traits       JSONB NOT NULL DEFAULT '{}',
  first_seen   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  last_seen    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  UNIQUE (app_id, anonymous_id)
);

CREATE TABLE sessions (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  app_id     UUID NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
  user_id    UUID REFERENCES users(id),
  started_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  ended_at   TIMESTAMPTZ,
  referrer   TEXT,
  utm_source VARCHAR(128),
  utm_medium VARCHAR(128),
  utm_campaign VARCHAR(128)
);

CREATE TABLE events (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  app_id      UUID NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
  session_id  UUID REFERENCES sessions(id),
  user_id     UUID REFERENCES users(id),
  name        VARCHAR(256) NOT NULL,
  properties  JSONB NOT NULL DEFAULT '{}',
  received_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
) PARTITION BY RANGE (received_at);

CREATE TABLE page_views (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  event_id   UUID NOT NULL REFERENCES events(id) ON DELETE CASCADE,
  url        TEXT NOT NULL,
  path       VARCHAR(1024),
  title      TEXT,
  duration_ms INT
);

CREATE TABLE funnels (
  id      UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  app_id  UUID NOT NULL REFERENCES apps(id) ON DELETE CASCADE,
  name    VARCHAR(128) NOT NULL,
  steps   JSONB NOT NULL DEFAULT '[]'
);
`,
  },

  // ── Social / Community ────────────────────────────────────────────────
  {
    id: "social",
    name: "Social / Community",
    description: "Users, posts, follows, reactions, and notifications",
    category: "social",
    dialect: "postgres",
    sql: `-- Social / Community schema
CREATE TABLE users (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  username     VARCHAR(32) NOT NULL UNIQUE,
  display_name VARCHAR(64),
  bio          TEXT,
  avatar_url   TEXT,
  website_url  TEXT,
  is_verified  BOOLEAN NOT NULL DEFAULT FALSE,
  created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE follows (
  follower_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  followee_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  PRIMARY KEY (follower_id, followee_id),
  CHECK (follower_id <> followee_id)
);

CREATE TABLE posts (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  author_id   UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  body        TEXT NOT NULL CHECK (char_length(body) <= 5000),
  media_urls  TEXT[] NOT NULL DEFAULT '{}',
  reply_to    UUID REFERENCES posts(id),
  repost_of   UUID REFERENCES posts(id),
  visibility  VARCHAR(16) NOT NULL DEFAULT 'public'
                CHECK (visibility IN ('public','followers','private')),
  created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  edited_at   TIMESTAMPTZ
);

CREATE TABLE reactions (
  post_id    UUID NOT NULL REFERENCES posts(id) ON DELETE CASCADE,
  user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  emoji      VARCHAR(8) NOT NULL DEFAULT 'heart',
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  PRIMARY KEY (post_id, user_id, emoji)
);

CREATE TABLE notifications (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  recipient   UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  actor_id    UUID REFERENCES users(id),
  kind        VARCHAR(32) NOT NULL
                CHECK (kind IN ('follow','reaction','reply','repost','mention')),
  post_id     UUID REFERENCES posts(id),
  read_at     TIMESTAMPTZ,
  created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE blocks (
  blocker_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  blocked_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  PRIMARY KEY (blocker_id, blocked_id)
);
`,
  },

  // ── SaaS / Multi-tenant ───────────────────────────────────────────────
  {
    id: "saas-multi-tenant",
    name: "SaaS Multi-Tenant",
    description: "Organizations, members, plans, subscriptions, and audit log",
    category: "saas",
    dialect: "postgres",
    sql: `-- SaaS multi-tenant schema
CREATE TABLE plans (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  slug         VARCHAR(64) NOT NULL UNIQUE,
  name         VARCHAR(128) NOT NULL,
  price_cents  INT NOT NULL,
  billing_interval VARCHAR(8) NOT NULL DEFAULT 'month'
                     CHECK (billing_interval IN ('month','year')),
  max_seats    INT,
  features     JSONB NOT NULL DEFAULT '{}'
);

CREATE TABLE organizations (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  slug       VARCHAR(64) NOT NULL UNIQUE,
  name       VARCHAR(128) NOT NULL,
  plan_id    UUID REFERENCES plans(id),
  trial_ends_at TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE users (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  email        VARCHAR(255) NOT NULL UNIQUE,
  display_name VARCHAR(128),
  avatar_url   TEXT,
  created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE org_members (
  org_id     UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  user_id    UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  role       VARCHAR(16) NOT NULL DEFAULT 'member'
               CHECK (role IN ('owner','admin','member')),
  invited_by UUID REFERENCES users(id),
  joined_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
  PRIMARY KEY (org_id, user_id)
);

CREATE TABLE subscriptions (
  id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id          UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  plan_id         UUID NOT NULL REFERENCES plans(id),
  provider        VARCHAR(32) NOT NULL DEFAULT 'stripe',
  provider_sub_id VARCHAR(256),
  status          VARCHAR(32) NOT NULL DEFAULT 'active'
                    CHECK (status IN ('trialing','active','past_due','cancelled','unpaid')),
  current_period_start TIMESTAMPTZ,
  current_period_end   TIMESTAMPTZ,
  cancelled_at    TIMESTAMPTZ,
  created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE api_keys (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id     UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  created_by UUID NOT NULL REFERENCES users(id),
  name       VARCHAR(128) NOT NULL,
  key_hash   TEXT NOT NULL UNIQUE,
  prefix     CHAR(8) NOT NULL,
  scopes     TEXT[] NOT NULL DEFAULT '{}',
  last_used_at TIMESTAMPTZ,
  expires_at   TIMESTAMPTZ,
  revoked_at   TIMESTAMPTZ,
  created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE audit_log (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  org_id     UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
  actor_id   UUID REFERENCES users(id),
  action     VARCHAR(128) NOT NULL,
  resource   VARCHAR(64),
  resource_id VARCHAR(256),
  metadata   JSONB NOT NULL DEFAULT '{}',
  ip_address INET,
  created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
`,
  },
];

export const CATEGORY_LABELS: Record<SchemaTemplate["category"], string> = {
  auth: "Auth / Users",
  blog: "Blog / CMS",
  ecommerce: "E-Commerce",
  task: "Task Management",
  analytics: "Analytics",
  social: "Social",
  saas: "SaaS",
};
