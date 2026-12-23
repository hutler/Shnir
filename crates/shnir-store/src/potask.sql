CREATE TABLE qa_imports(
 project TEXT NOT NULL, issue TEXT NOT NULL, task TEXT NOT NULL, revision INTEGER NOT NULL,
 cycle TEXT NOT NULL, data TEXT NOT NULL, approval TEXT NOT NULL,
 PRIMARY KEY(project,issue,revision),
 FOREIGN KEY(project,issue) REFERENCES issues(project,id) ON DELETE CASCADE
);
PRAGMA user_version=4;
