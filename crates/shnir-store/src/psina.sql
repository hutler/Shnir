-- One installation and one immutable local actor per operator link.
CREATE TABLE psina_links(
    actor TEXT PRIMARY KEY, project TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    installation TEXT NOT NULL, subject TEXT NOT NULL,
    mode TEXT NOT NULL DEFAULT 'standalone' CHECK(mode IN ('standalone','pilot','managed')),
    UNIQUE(installation,subject), UNIQUE(actor,installation,subject,project)
) STRICT;
ALTER TABLE sessions RENAME TO sessions_v4;
CREATE TABLE sessions(
    digest TEXT PRIMARY KEY, key_hash TEXT REFERENCES keys(digest), csrf TEXT NOT NULL,
    expires INTEGER NOT NULL, source TEXT NOT NULL DEFAULT 'key',
    actor TEXT, installation TEXT, subject TEXT, project TEXT,
    FOREIGN KEY(actor,installation,subject,project)
        REFERENCES psina_links(actor,installation,subject,project) ON DELETE CASCADE,
    CHECK((source='key' AND key_hash IS NOT NULL AND actor IS NULL AND installation IS NULL
          AND subject IS NULL AND project IS NULL)
       OR (source='psina' AND key_hash IS NULL AND actor IS NOT NULL AND installation IS NOT NULL
          AND subject IS NOT NULL AND project IS NOT NULL))
) STRICT;
INSERT INTO sessions(digest,key_hash,csrf,expires) SELECT * FROM sessions_v4;
DROP TABLE sessions_v4;
-- Old human and agent credentials do not revive on rollback. Technical
-- credentials and the separate local emergency administrator are unaffected.
CREATE TABLE psina_retired(digest TEXT PRIMARY KEY) STRICT;
PRAGMA user_version=5;
