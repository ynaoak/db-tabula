-- Multiple FK actions
CREATE TABLE departments (
  id    SERIAL      PRIMARY KEY,
  name  VARCHAR(100) NOT NULL UNIQUE
);

CREATE TABLE employees (
  id            SERIAL       PRIMARY KEY,
  department_id INTEGER      REFERENCES departments(id) ON DELETE SET NULL ON UPDATE CASCADE,
  manager_id    INTEGER      REFERENCES employees(id)   ON DELETE RESTRICT,
  name          VARCHAR(255) NOT NULL,
  hired_at      DATE         NOT NULL
);

CREATE TABLE projects (
  id           SERIAL      PRIMARY KEY,
  lead_id      INTEGER     NOT NULL REFERENCES employees(id) ON DELETE NO ACTION,
  name         VARCHAR(255) NOT NULL,
  deadline     DATE
);
