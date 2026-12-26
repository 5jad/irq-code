CREATE TABLE conversations (
  id INTEGER PRIMARY KEY,
  owner INTEGER NOT NULL,
  title TEXT NOT NULL,
  created_ms INTEGER NOT NULL
);

CREATE INDEX conversations_owner ON conversations (owner, id);

-- `receipt` is the proof of an answer that computed something, as JSON text.
CREATE TABLE messages (
  id INTEGER PRIMARY KEY,
  conversation INTEGER NOT NULL,
  owner INTEGER NOT NULL,
  role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
  content TEXT NOT NULL,
  receipt TEXT,
  created_ms INTEGER NOT NULL
);

CREATE INDEX messages_conversation ON messages (conversation, id);
CREATE INDEX messages_owner_time ON messages (owner, created_ms);
