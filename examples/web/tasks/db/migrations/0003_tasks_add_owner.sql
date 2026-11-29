ALTER TABLE tasks ADD COLUMN owner INTEGER NOT NULL DEFAULT 0;
CREATE INDEX tasks_by_owner ON tasks (owner);
