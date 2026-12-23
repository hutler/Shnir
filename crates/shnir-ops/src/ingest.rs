use super::*;
use shnir_core::{grouping, sanitize, title, transition};
use shnir_store::has_space;
use sqlx::{Sqlite, Transaction};
use std::collections::HashSet;

type Tx<'a> = Transaction<'a, Sqlite>;
fn meta(v: &V) -> Result<()> {
    let mut ids = HashSet::new();
    for f in v["attachments"].as_array().into_iter().flatten() {
        let cap = match f["kind"].as_str() {
            Some("screenshot") => return Err(BAD),
            Some("minidump") => 64,
            Some("log") => 2,
            _ => 4,
        };
        if f["size"].as_u64().ok_or(BAD)? > cap * 1024 * 1024 {
            return Err(Fault(413, "too_large"));
        }
        if !ids.insert(req(f, "file_id")?) {
            return Err(BAD);
        }
    }
    Ok(())
}
impl App {
    pub async fn receive(&self, a: &Actor, p: &str, mut v: V) -> Result<(u16, V)> {
        self.check(a, p, "ingest").await?;
        let result = self.accept(a, p, &mut v, false).await;
        if let Err(f) = &result {
            self.rejected(p, f.1).await;
        }
        result
    }
    pub async fn rejected(&self, p: &str, reason: &str) {
        // A full disk may also prevent writing the counter. Never turn a refusal into a receipt.
        if q("INSERT INTO counters VALUES(?,?,1) ON CONFLICT(project,metric) DO UPDATE SET total=total+1")
            .bind(p).bind(format!("rejected_{reason}")).execute(self.db()).await.is_err(){
            eprintln!("Event refused ({reason}), counter unavailable");
        }
    }
    pub async fn import_report(&self, a: &Actor, p: &str, mut v: V) -> Result<(u16, V)> {
        self.check(a, p, "publish").await?;
        let b = req(&v, "build_id")?;
        let build = self.build_info(p, b).await?;
        if build["ci"]["provider"] != "smelter"
            || build["report_sha256"].is_null()
            || build["report_sha256"] != v["tags"]["report_sha256"]
            || build["dump_sha256"] != v["attachments"][0]["sha256"]
            || v["event_id"] != format!("sm-{b}")
        {
            return Err(BAD);
        }
        let result = self.accept(a, p, &mut v, true).await?;
        self.audit(a, "import_smelter", p, req(&v, "event_id")?)
            .await?;
        Ok(result)
    }
    async fn accept(&self, a: &Actor, p: &str, v: &mut V, trusted: bool) -> Result<(u16, V)> {
        if v["schema_version"] != 1 {
            return Err(Fault(422, "unsupported_version"));
        }
        if !shnir_protocol::event(v)
            || v["kind"] == "feedback"
            || req(v, "event_id")?.starts_with("fb-")
        {
            return Err(BAD);
        }
        let session = matches!(
            v["kind"].as_str(),
            Some("session_start" | "session_end" | "performance")
        ) || (v["kind"] == "recovered" && v["episode_id"].is_string());
        if session {
            req(v, "session_id")?;
            req(v, "build_id")?;
            if v.get("attachments").is_some() {
                return Err(BAD);
            }
        }
        meta(v)?;
        sanitize(v);
        let id = req(v, "event_id")?;
        if id.starts_with("ue-UECC-Windows-") && a.actor != format!("ue:{p}") {
            return Err(Fault(422, "reserved_event_id"));
        }
        let time = DateTime::parse_from_rfc3339(v["occurred_at"].as_str().ok_or(BAD)?)
            .map_err(|_| BAD)?
            .to_utc()
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        let telemetry = a.allow("trusted_sessions") && v["session_id"].is_string();
        let checksum = if telemetry {
            hash(format!("session|{v}"))
        } else if trusted {
            hash(format!("trusted|{v}"))
        } else {
            hash(v.to_string())
        };
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let existing = q("SELECT receipt,checksum,state FROM events WHERE project=? AND id=?")
            .bind(p)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        let (code, receipt, state) = if let Some(row) = existing {
            if checksum != row.get::<String, _>("checksum") {
                return Err(Fault(409, "idempotency_conflict"));
            }
            (
                200,
                row.get::<String, _>("receipt"),
                row.get::<String, _>("state"),
            )
        } else {
            if !has_space(&self.store.root, 0).unwrap_or(false) {
                return Err(Fault(507, "storage_full"));
            }
            let n: i64 =
                scalar("SELECT count(*) FROM events WHERE project=? AND payload IS NOT NULL")
                    .bind(p)
                    .fetch_one(&mut *tx)
                    .await?;
            if n >= self.max_events {
                return Err(Fault(429, "project_quota"));
            }
            let receipt = uid();
            q("INSERT INTO events(project,id,receipt,checksum,accepted,occurred,payload,state,trust) VALUES(?,?,?,?,?,?,?,'queued',?)").bind(p).bind(id).bind(&receipt).bind(&checksum).bind(now()).bind(time).bind(v.to_string()).bind(if trusted||telemetry{"trusted"}else{"client"}).execute(&mut *tx).await?;
            if session {
                q("UPDATE events SET state='complete' WHERE project=? AND id=?")
                    .bind(p)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            } else {
                q("INSERT INTO jobs(project,id) VALUES(?,?)")
                    .bind(p)
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
            }
            for f in v["attachments"].as_array().into_iter().flatten() {
                q("INSERT INTO files(project,id,fid,kind,sha,size,state) VALUES(?,?,?,?,?,?,'pending')").bind(p).bind(id).bind(f["file_id"].as_str()).bind(f["kind"].as_str()).bind(f["sha256"].as_str()).bind(f["size"].as_i64()).execute(&mut *tx).await?;
            }
            (
                202,
                receipt,
                if session { "complete" } else { "queued" }.into(),
            )
        };
        let pending: Vec<String> = sqlx::query_scalar(
            "SELECT fid FROM files WHERE project=? AND id=? AND state='pending'",
        )
        .bind(p)
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        q("INSERT INTO counters VALUES(?,?,1) ON CONFLICT(project,metric) DO UPDATE SET total=total+1").bind(p).bind(if code==200{"repeated"}else{"accepted"}).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok((
            code,
            json!({"schema_version":1,"event_id":id,"receipt_id":receipt,"pending_files":pending,"state":state,"request_id":a.request}),
        ))
    }

    pub async fn work(&self, t: i64) -> Result<bool> {
        let lease = uid();
        let row=q("UPDATE jobs SET lease=?,until=?,tries=tries+1 WHERE rowid=(SELECT rowid FROM jobs WHERE until<=? ORDER BY until,rowid LIMIT 1) RETURNING project,id,tries").bind(&lease).bind(t+90).bind(t).fetch_optional(self.db()).await?;
        let Some(row) = row else { return Ok(false) };
        let p: &str = row.get("project");
        let id: &str = row.get("id");
        let tries: i64 = row.get("tries");
        if self.analyze(p, id, &lease, t).await.is_err() {
            let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
            if tries >= 3 {
                let changed = q("DELETE FROM jobs WHERE project=? AND id=? AND lease=?")
                    .bind(p)
                    .bind(id)
                    .bind(&lease)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                if changed > 0 {
                    q("UPDATE events SET state='quarantine' WHERE project=? AND id=?")
                        .bind(p)
                        .bind(id)
                        .execute(&mut *tx)
                        .await?;
                }
            } else {
                q("UPDATE jobs SET error='analysis_failed',until=? WHERE project=? AND id=? AND lease=?").bind(t+if tries==1{5}else{30}).bind(p).bind(id).bind(&lease).execute(&mut *tx).await?;
            }
            tx.commit().await?;
        }
        Ok(true)
    }
    async fn analyze(&self, p: &str, id: &str, lease: &str, t: i64) -> Result<()> {
        let r = q("SELECT payload,occurred,issue,trust FROM events WHERE project=? AND id=?")
            .bind(p)
            .bind(id)
            .fetch_one(self.db())
            .await?;
        let mut v: V = serde_json::from_str(r.get("payload")).map_err(|_| BAD)?;
        let trace = self.diagnose(p, id, &v).await?;
        if let Some(tr) = &trace {
            diagnostics::enrich(&mut v, tr);
        }
        let time: &str = r.get("occurred");
        let (fp, _) = grouping(&v);
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let n = q("DELETE FROM jobs WHERE project=? AND id=? AND lease=? AND until>?")
            .bind(p)
            .bind(id)
            .bind(lease)
            .bind(t)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(BAD);
        }
        let mut existing = r.get::<Option<String>, _>("issue");
        if let Some(tr) = &trace {
            let s = tr.to_string();
            q("INSERT INTO traces VALUES(?,?,1,?,?) ON CONFLICT(project,id) DO UPDATE SET original=CASE WHEN json_extract(original,'$.status')='dump_pending' THEN excluded.current ELSE original END,current=excluded.current,version=version+1 WHERE current!=excluded.current").bind(p).bind(id).bind(&s).bind(&s).execute(&mut *tx).await?;
            if let Some(old) = &existing {
                let row = q("SELECT count,fingerprint FROM issues WHERE project=? AND id=?")
                    .bind(p)
                    .bind(old)
                    .fetch_one(&mut *tx)
                    .await?;
                if row.get::<&str, _>("fingerprint") != fp {
                    let target: Option<String> =
                        scalar("SELECT id FROM issues WHERE project=? AND fingerprint=?")
                            .bind(p)
                            .bind(&fp)
                            .fetch_optional(&mut *tx)
                            .await?;
                    if row.get::<i64, _>("count") == 1 && target.is_none() {
                        q("UPDATE issues SET fingerprint=?,title=?,revision=revision+1 WHERE project=? AND id=?").bind(&fp).bind(title(&v)).bind(p).bind(old).execute(&mut *tx).await?;
                    } else {
                        q("UPDATE issues SET count=count-1,revision=revision+1,first_seen=coalesce((SELECT min(occurred) FROM events WHERE project=? AND issue=? AND id!=?),first_seen),last_seen=coalesce((SELECT max(occurred) FROM events WHERE project=? AND issue=? AND id!=?),last_seen) WHERE project=? AND id=?").bind(p).bind(old).bind(id).bind(p).bind(old).bind(id).bind(p).bind(old).execute(&mut *tx).await?;
                        existing = None;
                    }
                }
            }
        }
        let issue = if let Some(existing) = existing {
            existing
        } else {
            let row=q("INSERT INTO issues VALUES(?,?,?,?,?,?,?,?,1,'New','',1,NULL,NULL) ON CONFLICT(project,fingerprint) DO UPDATE SET count=count+1,first_seen=min(first_seen,excluded.first_seen),last_seen=max(last_seen,excluded.last_seen),revision=revision+1 RETURNING *").bind(p).bind(uid()).bind(fp).bind(title(&v)).bind(v["kind"].as_str()).bind(v["severity"].as_str()).bind(time).bind(time).fetch_one(&mut *tx).await?;
            let issue: String = row.get("id");
            let closed = row.get::<Option<i64>, _>("closed");
            if row.get::<&str, _>("status") == "Resolved"
                && r.get::<&str, _>("trust") == "trusted"
                && closed
                    .is_some_and(|c| time > stamp(c).as_str() && time <= stamp(t + 300).as_str())
                && let (Some(fix), Some(build)) =
                    (row.get::<Option<String>, _>("fix"), v["build_id"].as_str())
            {
                let yes:bool=scalar("WITH RECURSIVE lineage(id) AS (SELECT id FROM releases WHERE project=? AND id=? UNION SELECT previous FROM releases JOIN lineage ON releases.id=lineage.id WHERE project=?) SELECT EXISTS(SELECT 1 FROM lineage WHERE id=?)").bind(p).bind(build).bind(p).bind(fix).fetch_one(&mut *tx).await?;
                if yes {
                    q("UPDATE issues SET status='Regressed' WHERE project=? AND id=?")
                        .bind(p)
                        .bind(&issue)
                        .execute(&mut *tx)
                        .await?;
                    history(&mut tx, p, &issue, "worker", "Regressed", row.get("owner")).await?;
                }
            }
            issue
        };
        q("UPDATE events SET issue=?,state=CASE WHEN EXISTS(SELECT 1 FROM files WHERE project=? AND id=? AND state!='available') THEN 'partial' ELSE 'complete' END WHERE project=? AND id=?").bind(issue).bind(p).bind(id).bind(p).bind(id).execute(&mut *tx).await?;
        if let Some(prev) = r.get::<Option<&str>, _>("issue") {
            q("DELETE FROM issues WHERE project=? AND id=? AND count=0 AND NOT EXISTS(SELECT 1 FROM history WHERE project=? AND issue=?)").bind(p).bind(prev).bind(p).bind(prev).execute(&mut *tx).await?;
        }
        if let Some(tr) = &trace
            && tr["status"] != "complete"
        {
            q("UPDATE events SET state='partial' WHERE project=? AND id=?")
                .bind(p)
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        q("UPDATE projects SET generation=generation+1 WHERE id=?")
            .bind(p)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn change(&self, a: &Actor, p: &str, i: &str, revision: i64, v: &V) -> Result<V> {
        self.check(a, p, "write").await?;
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let old = q("SELECT * FROM issues WHERE project=? AND id=?")
            .bind(p)
            .bind(i)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(MISSING)?;
        if old.get::<i64, _>("revision") != revision {
            return Err(Fault(409, "revision_conflict"));
        }
        let status = v["status"].as_str().unwrap_or(old.get("status"));
        if !transition(old.get("status"), status) {
            return Err(BAD);
        }
        let owner = v["owner"].as_str().unwrap_or(old.get("owner"));
        if owner.len() > 128 {
            return Err(BAD);
        }
        let fix = v["fix_build_id"]
            .as_str()
            .filter(|x| !x.is_empty())
            .or(old.get("fix"));
        let closed = if status == "Resolved" && old.get::<&str, _>("status") != "Resolved" {
            Some(now())
        } else {
            old.get("closed")
        };
        q("UPDATE issues SET status=?,owner=?,revision=revision+1,closed=?,fix=? WHERE project=? AND id=?").bind(status).bind(owner).bind(closed).bind(fix).bind(p).bind(i).execute(&mut *tx).await?;
        history(&mut tx, p, i, &a.actor, status, owner).await?;
        q("UPDATE projects SET generation=generation+1 WHERE id=?")
            .bind(p)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(json!({"issue_id":i,"status":status,"revision":revision+1}))
    }
}
async fn history(
    tx: &mut Tx<'_>,
    p: &str,
    i: &str,
    actor: &str,
    status: &str,
    owner: &str,
) -> Result<()> {
    q("INSERT INTO history VALUES(?,?,?,?,?,?)")
        .bind(p)
        .bind(i)
        .bind(actor)
        .bind(status)
        .bind(instant())
        .bind(owner)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
