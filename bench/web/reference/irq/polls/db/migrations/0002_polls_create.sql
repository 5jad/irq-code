CREATE TABLE polls (
  id INTEGER PRIMARY KEY,
  author INTEGER NOT NULL,
  question TEXT NOT NULL
);
-- An option's number within its poll is `position`, from 1.
CREATE TABLE options (
  poll INTEGER NOT NULL,
  position INTEGER NOT NULL,
  text TEXT NOT NULL,
  PRIMARY KEY (poll, position)
);
-- One vote per user per poll, enforced by the key as well as by the code.
CREATE TABLE votes (
  poll INTEGER NOT NULL,
  voter INTEGER NOT NULL,
  position INTEGER NOT NULL,
  PRIMARY KEY (poll, voter)
);
