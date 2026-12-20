-- JSON / JSONB columns
CREATE TABLE settings (
  id          SERIAL   PRIMARY KEY,
  entity_type TEXT     NOT NULL,
  entity_id   INTEGER  NOT NULL,
  data        JSONB    NOT NULL DEFAULT '{}',
  metadata    JSON,
  created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT uq_settings_entity UNIQUE (entity_type, entity_id)
);

CREATE TABLE audit_log (
  id          BIGSERIAL    PRIMARY KEY,
  table_name  TEXT         NOT NULL,
  record_id   TEXT         NOT NULL,
  operation   TEXT         NOT NULL,
  old_data    JSONB,
  new_data    JSONB,
  changed_by  UUID,
  changed_at  TIMESTAMPTZ  NOT NULL DEFAULT now()
);
