CREATE TABLE posts (
  id INTEGER PRIMARY KEY,
  author INTEGER NOT NULL,
  title TEXT NOT NULL,
  content TEXT NOT NULL
);
CREATE TABLE comments (
  id INTEGER PRIMARY KEY,
  post INTEGER NOT NULL,
  author INTEGER NOT NULL,
  text TEXT NOT NULL
);
CREATE INDEX comments_by_post ON comments (post);
