CREATE TABLE tasks (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    completed INTEGER NOT NULL DEFAULT 0,
    due_date TEXT,
    priority INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX idx_tasks_pending ON tasks (due_date) WHERE completed = 0;
