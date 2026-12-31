-- The file of the tasks as release 76 makes it, with two made-up tasks. Release 77 writes the same one.
CREATE TABLE tasks (
  id TEXT PRIMARY KEY, user_id TEXT NOT NULL, own TEXT NOT NULL UNIQUE, request TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('waiting','working','needs_you','ready','checking','unclear','failed','stopped','done')),
  why TEXT, question TEXT, choices TEXT, result TEXT, cut INTEGER NOT NULL DEFAULT 0,
  touched INTEGER NOT NULL DEFAULT 0, stopping INTEGER NOT NULL DEFAULT 0,
  since INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);
CREATE INDEX tasks_of ON tasks (user_id, updated_at);
CREATE TABLE turns (
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, n INTEGER NOT NULL,
  message_id TEXT NOT NULL UNIQUE, run TEXT, words TEXT, at INTEGER NOT NULL,
  PRIMARY KEY (task_id, n)
);
CREATE TABLE writes (
  id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE, at INTEGER NOT NULL
);
-- As it adds it by itself when it opens the file.
ALTER TABLE turns ADD COLUMN allowed INTEGER;
PRAGMA user_version = 1;
INSERT INTO tasks(id,user_id,own,request,state,touched,since,created_at,updated_at) VALUES('t1','u1','k1','A made-up task','working',1,1,1,1),('t2','u1','k2','Another made-up task','ready',1,1,1,1);
INSERT INTO turns(task_id,n,message_id,run,at) VALUES('t1',1,'m1','r1',1),('t2',1,'m2','r2',1);
INSERT INTO writes(id,task_id,at) VALUES('m1','t1',1),('m2','t2',1);
