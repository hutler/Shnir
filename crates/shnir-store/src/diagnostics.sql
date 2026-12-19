CREATE TABLE builds(
 project TEXT REFERENCES projects(id), id TEXT, manifest TEXT NOT NULL,
 PRIMARY KEY(project,id)
);
CREATE UNIQUE INDEX build_attempt ON builds(project,json_extract(manifest,'$.ci.instance'),
 json_extract(manifest,'$.ci.project'),json_extract(manifest,'$.ci.run_id'),json_extract(manifest,'$.ci.attempt_id'));
CREATE TABLE build_modules(project TEXT,build TEXT,debug_id TEXT,name TEXT,image_sha TEXT,
 PRIMARY KEY(project,build,debug_id),FOREIGN KEY(project,build) REFERENCES builds(project,id));
CREATE INDEX module_key ON build_modules(project,debug_id);
CREATE TABLE symbols(project TEXT,debug_id TEXT,kind TEXT,sha TEXT,size INTEGER,path TEXT,
 PRIMARY KEY(project,debug_id,kind));
CREATE TABLE assignments(seq INTEGER PRIMARY KEY,project TEXT,channel TEXT,build TEXT,at INTEGER,actor TEXT,
 FOREIGN KEY(project,build) REFERENCES builds(project,id));
CREATE TABLE traces(project TEXT,id TEXT,version INTEGER,original TEXT,current TEXT,
 PRIMARY KEY(project,id),FOREIGN KEY(project,id) REFERENCES events(project,id) ON DELETE CASCADE);
CREATE INDEX events_build ON events(project,json_extract(payload,'$.build_id')) WHERE json_valid(payload);
PRAGMA user_version=2;
