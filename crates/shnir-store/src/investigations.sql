ALTER TABLE keys ADD COLUMN propose INTEGER NOT NULL DEFAULT 0;
ALTER TABLE keys ADD COLUMN provider TEXT NOT NULL DEFAULT '';
ALTER TABLE keys ADD COLUMN telemetry INTEGER NOT NULL DEFAULT 0;
CREATE TABLE mcp_sessions(id TEXT PRIMARY KEY,digest TEXT NOT NULL REFERENCES keys(digest) ON DELETE CASCADE,expires INTEGER NOT NULL);
CREATE TABLE changes(project TEXT,base TEXT,build TEXT,data TEXT NOT NULL,PRIMARY KEY(project,base,build));
CREATE TABLE proposals(project TEXT,id TEXT,issue TEXT,actor TEXT,idem TEXT,checksum TEXT,data TEXT,status TEXT,revision INTEGER,reason TEXT,created INTEGER,PRIMARY KEY(project,id),UNIQUE(project,actor,idem),FOREIGN KEY(project,issue) REFERENCES issues(project,id) ON DELETE CASCADE);
CREATE INDEX proposal_issue ON proposals(project,issue,created);
CREATE TABLE links(project TEXT,issue TEXT,external TEXT,task TEXT,PRIMARY KEY(project,issue),FOREIGN KEY(project,issue) REFERENCES issues(project,id) ON DELETE CASCADE);
CREATE TABLE spending(project TEXT,issue TEXT,day INTEGER,actor TEXT,preview TEXT,provider TEXT,reserved INTEGER,PRIMARY KEY(project,preview));
CREATE TABLE positions(cursor TEXT PRIMARY KEY,project TEXT,owner TEXT,pos INTEGER,expires INTEGER);
CREATE TABLE feed(seq INTEGER PRIMARY KEY AUTOINCREMENT,project TEXT,event TEXT,at INTEGER);
CREATE INDEX feed_project ON feed(project,seq);
CREATE TRIGGER stream_event AFTER INSERT ON events BEGIN
 INSERT INTO feed(project,event,at) VALUES(new.project,new.id,new.accepted);
 DELETE FROM feed WHERE project=new.project AND seq <= (SELECT seq FROM feed WHERE project=new.project ORDER BY seq DESC LIMIT 1 OFFSET 2048);
END;
CREATE INDEX game_sessions ON events(project,json_extract(payload,'$.session_id'),trust) WHERE payload IS NOT NULL AND json_valid(payload);
CREATE TABLE rule_state(project TEXT,rule TEXT,value TEXT,PRIMARY KEY(project,rule));
CREATE TRIGGER issue_rule_reset AFTER UPDATE OF status ON issues
WHEN new.status NOT IN ('New','Regressed') BEGIN
 DELETE FROM rule_state WHERE project=new.project AND rule='issue-'||new.id;
END;
CREATE TABLE notifications(id TEXT PRIMARY KEY,project TEXT,rule TEXT,body TEXT,at INTEGER,attempts INTEGER DEFAULT 0,due INTEGER,status TEXT,error TEXT,destination TEXT);
CREATE INDEX deliver ON notifications(status,due);
PRAGMA user_version=3;
