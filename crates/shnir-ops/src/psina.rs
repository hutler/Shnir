//! Private server-side API for the mutually authenticated PSina adapter.
//! Never expose these commands through the native bearer/session endpoints.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::fmt::Write;

fn require(ok: bool) -> Result<()> {
    if ok { Ok(()) } else { Err(DENY) }
}

fn fresh(v: &V) -> Result<()> {
    let now = Utc::now().timestamp_millis();
    require(
        v["until"]
            .as_i64()
            .is_some_and(|t| t > now && t <= now + 5000),
    )
}

impl App {
    pub async fn psina(&self, op: &str, v: &V) -> Result<V> {
        let inst = req(v, "installation")?;
        let p = req(v, "project")?;
        require(id(p) && id(inst))?;
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let db = &mut *tx;
        if op == "inventory" {
            let rows = q("SELECT actor,role,owner,expires,revoked,raw FROM keys WHERE project=? ORDER BY actor")
                .bind(p).fetch_all(&mut *db).await?;
            let items: Vec<_> = rows
                .iter()
                .map(|r| {
                    json!({
                        "actor":r.get::<&str,_>("actor"),"role":r.get::<&str,_>("role"),
                        "owner":r.get::<&str,_>("owner"),"expires":r.get::<i64,_>("expires"),
                        "revoked":r.get::<bool,_>("revoked"),"raw":r.get::<bool,_>("raw")
                    })
                })
                .collect();
            let tracked =
                q("SELECT mode,actor,subject,installation FROM psina_links WHERE project=?")
                    .bind(p)
                    .fetch_all(&mut *db)
                    .await?;
            let mut mode = "standalone";
            if let Some(link) = tracked.first() {
                require(
                    tracked.len() == 1
                        && link.get::<&str, _>("actor") == req(v, "actor")?
                        && link.get::<&str, _>("subject") == req(v, "subject")?
                        && link.get::<&str, _>("installation") == inst,
                )?;
                mode = link.get("mode");
            }
            let result = json!({"schema":5,"mode":mode,"linked":!tracked.is_empty(),"keys":items});
            tx.commit().await?;
            return Ok(result);
        }
        if matches!(op, "identify" | "link") {
            let actor:String=scalar("SELECT k.actor FROM keys k JOIN projects p ON p.id=k.project
                WHERE k.digest=? AND k.project=? AND k.role IN ('operator','reader') AND p.archived=0
                AND k.revoked=0 AND k.expires>unixepoch()
                AND NOT EXISTS(SELECT 1 FROM psina_retired WHERE digest=k.digest)
                AND NOT EXISTS(SELECT 1 FROM psina_links WHERE project=k.project)")
                .bind(hash(req(v,"key")?)).bind(p).fetch_optional(&mut *db).await?.ok_or(DENY)?;
            if op == "link" {
                require(v["actor"] == actor)?;
                q("INSERT INTO psina_links(actor,project,installation,subject) VALUES(?,?,?,?)")
                    .bind(&actor)
                    .bind(p)
                    .bind(inst)
                    .bind(req(v, "subject")?)
                    .execute(&mut *db)
                    .await?;
            }
            tx.commit().await?;
            return Ok(json!({"actor":actor}));
        }
        let actor = req(v, "actor")?;
        let sub = req(v, "subject")?;
        let row = q("SELECT l.mode,k.role,k.raw FROM psina_links l
            JOIN projects p ON p.id=l.project LEFT JOIN keys k ON k.actor=l.actor AND k.project=l.project
            AND k.role IN ('operator','reader') AND k.revoked=0 AND k.expires>unixepoch()
            WHERE l.installation=? AND l.project=? AND l.actor=? AND l.subject=?
            AND ((p.archived=0 AND k.actor IS NOT NULL) OR ?)")
        .bind(inst)
        .bind(p)
        .bind(actor)
        .bind(sub)
        .bind(op=="mode" && v["mode"]=="standalone")
        .fetch_optional(&mut *db)
        .await?
        .ok_or(DENY)?;
        let mode = row.get::<&str, _>("mode");
        if op == "resume" {
            let result = json!({"mode":mode,"actor":actor});
            tx.commit().await?;
            return Ok(result);
        }
        if op == "mode" {
            let next = req(v, "mode")?;
            require(matches!(next, "managed" | "pilot" | "standalone"))?;
            if next != mode {
                require(mode != "standalone" || next == "pilot")?;
                // Invalidate Native and PSina sessions on both sides of the boundary.
                q("INSERT OR IGNORE INTO psina_retired SELECT digest FROM keys
                    WHERE project=? AND role NOT IN ('ingest','publisher','admin')
                    AND (actor=? OR (role='agent' AND owner=?) OR ?='managed' OR ?='managed')")
                .bind(p)
                .bind(actor)
                .bind(actor)
                .bind(next)
                .bind(mode)
                .execute(&mut *db)
                .await?;
                q(
                    "DELETE FROM sessions WHERE key_hash IN (SELECT digest FROM psina_retired)
                    OR (installation=? AND actor=?)",
                )
                .bind(inst)
                .bind(actor)
                .execute(&mut *db)
                .await?;
                q("DELETE FROM mcp_sessions WHERE digest IN (SELECT digest FROM psina_retired)")
                    .execute(&mut *db)
                    .await?;
                q("UPDATE psina_links SET mode=? WHERE actor=?")
                    .bind(next)
                    .bind(actor)
                    .execute(&mut *db)
                    .await?;
                q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,?,?,?,?,?)")
                    .bind(now()).bind(actor).bind("psina.mode").bind(next).bind(p).bind(inst).bind(uid())
                    .execute(&mut *db).await?;
            }
            tx.commit().await?;
            return Ok(json!({"mode":next}));
        }
        require(mode != "standalone")?;
        fresh(v)?;
        let machine = op == "agent.summary";
        let mut trace = uid();
        let result = if op == "sign-in" {
            let expires = v["expires"].as_i64().ok_or(DENY)?;
            require(expires > now() && expires <= now() + 300)?;
            let token = uid();
            trace = hash(&token)[..16].to_owned();
            q("DELETE FROM sessions WHERE expires<=unixepoch()")
                .execute(&mut *db)
                .await?;
            q("INSERT INTO sessions(digest,csrf,expires,source,actor,installation,subject,project)
                VALUES(?,?,?,'psina',?,?,?,?)")
                .bind(hash(&token)).bind(uid()).bind(expires).bind(actor).bind(inst).bind(sub)
                .bind(p).execute(&mut *db).await?;
            json!({"session":token,"actor":actor,"source":"psina"})
        } else {
            if !machine {
                let key = hash(req(v, "session")?);
                trace = key[..16].to_owned();
                q(
                    "SELECT 1 FROM sessions WHERE digest=? AND source='psina' AND actor=?
                    AND subject=? AND installation=? AND project=? AND expires>unixepoch()",
                )
                .bind(key)
                .bind(actor)
                .bind(sub)
                .bind(inst)
                .bind(p)
                .fetch_optional(&mut *db)
                .await?
                .ok_or(DENY)?;
            }
            match op {
                "summary" | "search" | "export" | "agent.summary" => {
                    // Only closed enums and counts, never titles, user text, IDs,
                    // exception data, file metadata, URLs or the raw event payload.
                    let filter = if op == "search" { req(v, "q")? } else { "" };
                    let groups = q("SELECT severity,count(*) n FROM events
                         JOIN issues ON issues.project=events.project AND issues.id=events.issue
                         WHERE events.project=? AND severity IN ('info','warning','error','fatal')
                         AND (?='' OR severity=?) GROUP BY severity ORDER BY severity")
                    .bind(p)
                    .bind(filter)
                    .bind(filter)
                    .fetch_all(&mut *db)
                    .await?;
                    let mut csv = String::from("severity,count\n");
                    let mut items = Vec::new();
                    for group in groups {
                        let severity = group.get::<&str, _>("severity");
                        let n = group.get::<i64, _>("n");
                        writeln!(csv, "{severity},{n}").map_err(|_| DENY)?;
                        items.push(json!({"severity":severity,"count":n}));
                    }
                    if op == "export" {
                        json!({"csv":csv})
                    } else {
                        json!({"items":items})
                    }
                }
                "detail" | "detail-confirm" => {
                    // Only the existing, locally authorised human session may read
                    // one issue. Never select user text, events, owners or files.
                    require(v["detail"] == true && !machine)?;
                    let issue = req(v, "issue")?;
                    require(issue.len() == 32 && issue.bytes().all(|c| c.is_ascii_hexdigit()))?;
                    let record = q("SELECT kind,severity,status,count,revision,first_seen,last_seen
                        FROM issues WHERE project=? AND id=?
                        AND kind IN ('crash','error','warning','assert','ensure','hang','recovered','performance','feedback','diagnostic','session_start','session_end')
                        AND severity IN ('info','warning','error','fatal')
                        AND status IN ('New','Open','Investigating','Regressed','Resolved','Ignored')")
                        .bind(p).bind(issue).fetch_optional(&mut *db).await?.ok_or(DENY)?;
                    let stamp = |field: &str| {
                        chrono::DateTime::parse_from_rfc3339(record.get::<&str, _>(field))
                            .map(|t| t.timestamp())
                            .map_err(|_| DENY)
                    };
                    json!({"issue_id":issue,"kind":record.get::<&str,_>("kind"),
                        "status":record.get::<&str,_>("status"),
                        "severity":record.get::<&str,_>("severity"),
                        "count":record.get::<i64,_>("count"),"revision":record.get::<i64,_>("revision"),
                        "first_seen":stamp("first_seen")?,"last_seen":stamp("last_seen")?})
                }
                "dump" | "attachment" | "file" => {
                    require(
                        row.get::<&str, _>("role") == "operator"
                            && row.get::<bool, _>("raw")
                            && v["operator"] == true
                            && v["raw"] == true,
                    )?;
                    let file=q("SELECT f.path,f.sha,f.size,f.kind FROM files f JOIN events e
                        ON e.project=f.project AND e.id=f.id WHERE f.project=? AND f.id=? AND f.fid=?
                        AND f.state='available' AND e.accepted>unixepoch()-14*86400")
                        .bind(p).bind(req(v,"event")?).bind(req(v,"file")?)
                        .fetch_optional(&mut *db).await?.ok_or(DENY)?;
                    require(matches!(
                        (op, file.get::<&str, _>("kind")),
                        ("dump" | "file", "minidump") | ("attachment" | "file", "log")
                    ))?;
                    let name = file.get::<&str, _>("path");
                    require(name.len() == 32 && name.bytes().all(|c| c.is_ascii_hexdigit()))?;
                    let path = self.store.root.join("blobs").join(name);
                    let metadata = tokio::fs::symlink_metadata(&path).await?;
                    require(
                        metadata.is_file()
                            && metadata.len() <= 64 * 1024 * 1024
                            && metadata.len() as i64 == file.get::<i64, _>("size"),
                    )?;
                    let bytes = tokio::fs::read(path).await?;
                    require(hash(&bytes) == file.get::<&str, _>("sha"))?;
                    json!({"content_base64":STANDARD.encode(bytes)})
                }
                _ => return Err(DENY),
            }
        };
        let principal = if machine {
            req(v, "executor_id")?
        } else {
            actor
        };
        q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,?,?,?,?,?)")
            .bind(now()).bind(principal).bind(format!("psina.{op}")).bind(sub).bind(p).bind(trace)
            .bind(req(v,"request_id")?).execute(&mut *db).await?;
        fresh(v)?;
        tx.commit().await?;
        Ok(result)
    }
}
