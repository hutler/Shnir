use super::*;
use std::time::{Duration, Instant};
const STALE: Fault = Fault(409, "stale_snapshot");
impl Actor {
    pub fn permitted(&self, name: &str) -> bool {
        OPS.iter()
            .find(|o| o["name"] == name)
            .and_then(|o| o["required_scopes"].as_array())
            .is_some_and(|scopes| {
                scopes
                    .iter()
                    .all(|s| self.allow(s.as_str().unwrap_or_default()))
            })
    }
}
pub(crate) fn safe_text(v: &V) -> Result<String> {
    let s = v
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 900)
        .ok_or(BAD)?;
    Ok(shnir_core::scrub(s))
}
pub(crate) fn validate_diagnosis(v: &V, ctx: &V) -> Result<V> {
    let refs = v["evidence_refs"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= 8)
        .ok_or(Fault(422, "insufficient_evidence"))?;
    if refs.iter().any(|r| {
        !r.is_string()
            || !ctx["facts"].as_array().is_some_and(|a| {
                a.iter()
                    .any(|f| f["ref"] == *r && f["value"]["omitted"].is_null())
            })
    }) {
        return Err(Fault(422, "invalid_evidence"));
    }
    let list = |name: &str| -> Result<Vec<String>> {
        v[name]
            .as_array()
            .filter(|a| a.len() <= 8)
            .ok_or(BAD)?
            .iter()
            .map(safe_text)
            .collect()
    };
    let steps = list("verification_steps")?;
    if steps.is_empty() {
        return Err(BAD);
    }
    let counter = if v.get("counterevidence").is_some() {
        list("counterevidence")?
    } else {
        vec![]
    };
    Ok(
        json!({"hypothesis":safe_text(&v["hypothesis"])?,"evidence_refs":refs,"counterevidence":counter,"verification_steps":steps,"missing":ctx["missing"]}),
    )
}
impl App {
    pub(crate) async fn live(&self, a: &Actor) -> Result<()> {
        if q("SELECT 1 FROM keys WHERE digest=? AND revoked=0 AND (expires=0 OR expires>unixepoch())").bind(&a.digest).fetch_optional(self.db()).await?.is_none(){return Err(UNAUTH)}
        Ok(())
    }
    pub(crate) async fn snapshot(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        Box::pin(self.op(a,"get_context",json!({"project_id":p,"issue_id":req(v,"issue_id")?,"event_id":req(v,"event_id")?,"max_bytes":65536}))).await
    }
    async fn wait(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        let expired = Fault(410, "cursor_expired");
        let pos: i64 = if let Some(cursor) = v["cursor"].as_str() {
            scalar("SELECT pos FROM positions WHERE cursor=? AND project=? AND owner=? AND expires>unixepoch()").bind(cursor).bind(p).bind(&a.digest).fetch_optional(self.db()).await?.ok_or(expired.clone())?
        } else {
            scalar("SELECT coalesce(max(seq),0) FROM feed WHERE project=?")
                .bind(p)
                .fetch_one(self.db())
                .await?
        };
        let until =
            Instant::now() + Duration::from_millis(v["timeout_ms"].as_u64().unwrap_or_default());
        loop {
            self.live(a).await?;
            let rows =
                q("SELECT seq,event,at FROM feed WHERE project=? AND seq>? ORDER BY seq LIMIT 51")
                    .bind(p)
                    .bind(pos)
                    .fetch_all(self.db())
                    .await?;
            if !rows.is_empty() || Instant::now() >= until {
                if pos > 0
                    && q("SELECT 1 FROM feed WHERE project=? AND seq=?")
                        .bind(p)
                        .bind(pos)
                        .fetch_optional(self.db())
                        .await?
                        .is_none()
                {
                    return Err(expired);
                }
                if pos == 0
                    && v.get("cursor").is_some()
                    && scalar::<_, i64>("SELECT count(*) FROM feed WHERE project=?")
                        .bind(p)
                        .fetch_one(self.db())
                        .await?
                        >= 2048
                {
                    return Err(expired);
                }
                let mut tail = pos;
                let items: Vec<_> = rows
                    .iter()
                    .take(50)
                    .map(|r| {
                        tail = r.get("seq");
                        json!({"event_id":r.get::<&str,_>("event"),"at":stamp(r.get("at"))})
                    })
                    .collect();
                let cursor = hash(format!("{}|{p}|{tail}", a.digest));
                q("DELETE FROM positions WHERE expires<=unixepoch()")
                    .execute(self.db())
                    .await?;
                q("INSERT OR REPLACE INTO positions VALUES(?,?,?,?,?)")
                    .bind(&cursor)
                    .bind(p)
                    .bind(&a.digest)
                    .bind(tail)
                    .bind(now() + 86400)
                    .execute(self.db())
                    .await?;
                self.live(a).await?;
                return Ok(json!({"items":items,"next_cursor":cursor,"more":rows.len()>50}));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    pub(crate) async fn investigate(&self, a: &Actor, p: &str, name: &str, v: &V) -> Result<V> {
        match name {
            "wait_for_events" => self.wait(a, p, v).await,
            "get_related_changes" => self.related(a, p, v).await,
            "list_proposals" => {
                let i = req(v, "issue_id")?;
                let mut items = vec![];

                let rows = q("SELECT * FROM proposals WHERE project=? AND issue=? ORDER BY created DESC,id LIMIT 21")
                    .bind(p).bind(i).fetch_all(self.db()).await?;
                for row in rows.iter().take(20) {
                    let mut data: V = serde_json::from_str(row.get("data")).map_err(|_| BAD)?;
                    data["status"] = json!(row.get::<&str, _>("status"));
                    data["revision"] = json!(row.get::<i64, _>("revision"));
                    data["reason"] = json!(row.get::<Option<String>, _>("reason"));
                    let stale = match self.snapshot(a, p, &data).await {
                        Ok(ctx) => ctx["snapshot_id"] != data["snapshot_id"],
                        Err(Fault(404 | 410, _)) => true,
                        Err(e) => return Err(e),
                    };
                    data["stale"] = json!(stale);
                    items.push(data)
                }
                let task: Option<String> =
                    scalar("SELECT task FROM links WHERE project=? AND issue=?")
                        .bind(p)
                        .bind(i)
                        .fetch_optional(self.db())
                        .await?;
                Ok(json!({"items":items,"beads_id":task,"truncated":rows.len()>20}))
            }
            "get_handoff" => {
                let proposal = req(v, "proposal_id")?;
                let raw: String = scalar("SELECT data FROM proposals WHERE project=? AND id=?")
                    .bind(p)
                    .bind(proposal)
                    .fetch_optional(self.db())
                    .await?
                    .ok_or(MISSING)?;
                let data: V = serde_json::from_str(&raw).map_err(|_| BAD)?;
                let ctx = self.snapshot(a, p, &data).await?;
                if ctx["snapshot_id"] != data["snapshot_id"] {
                    return Err(STALE);
                }
                let b = ctx["facts"]
                    .as_array()
                    .ok_or(BAD)?
                    .iter()
                    .find(|f| f["source"] == "build")
                    .ok_or(Fault(422, "build_unregistered"))?;
                let build = &b["value"];
                Ok(
                    json!({"project_id":p,"issue_id":data["issue_id"],"proposal_id":proposal,"event_id":data["event_id"],"snapshot_id":ctx["snapshot_id"],"build_id":ctx["facts"][0]["value"]["build_id"],"source_refs":build["sources"],"ci":build["ci"],"run_url":build["run_url"],"package_hash":build["package"]["sha256"]}),
                )
            }
            "propose_diagnosis" | "preview_analysis" | "ask" => {
                let i = req(v, "issue_id")?;
                let sum = hash(v.to_string());
                if name == "propose_diagnosis"
                    && let Some(r) = q(
                        "SELECT id,checksum FROM proposals WHERE project=? AND actor=? AND idem=?",
                    )
                    .bind(p)
                    .bind(&a.actor)
                    .bind(req(v, "idempotency_key")?)
                    .fetch_optional(self.db())
                    .await?
                {
                    return repeated(&r, &sum);
                }
                let ctx = self.snapshot(a, p, v).await?;
                if ctx["snapshot_id"] != v["snapshot_id"] {
                    return Err(STALE);
                }
                if name != "propose_diagnosis" {
                    return self.analysis(a, p, v, &ctx, name == "ask").await;
                }
                self.check(a, p, "agent.propose").await?;
                let mut data = validate_diagnosis(v, &ctx)?;
                let id = uid();
                for k in ["event_id", "issue_id", "snapshot_id"] {
                    data[k] = v[k].clone()
                }
                data["author_id"] = json!(a.actor);
                data["owner"] = json!(a.owner);
                data["created_at"] = json!(instant());
                data["proposal_id"] = json!(id);
                if data.to_string().len() > 12000 {
                    return Err(Fault(413, "too_large"));
                }
                let r=q("INSERT INTO proposals VALUES(?,?,?,?,?,?,?,'pending',1,NULL,unixepoch()) ON CONFLICT(project,actor,idem) DO UPDATE SET idem=excluded.idem RETURNING id,checksum").bind(p).bind(id).bind(i).bind(&a.actor).bind(req(v,"idempotency_key")?).bind(&sum).bind(data.to_string()).fetch_one(self.db()).await?;
                repeated(&r, &sum)
            }
            _ => Err(BAD),
        }
    }
    pub async fn review(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        self.check(a, p, "write").await?;
        let id = req(v, "proposal_id")?;
        let decision = req(v, "decision")?;
        if !matches!(decision, "accepted" | "rejected") {
            return Err(BAD);
        }
        let reason = safe_text(&v["reason"])?;
        let revision = v["revision"].as_i64().ok_or(BAD)?;
        let raw: String = scalar("SELECT data FROM proposals WHERE project=? AND id=?")
            .bind(p)
            .bind(id)
            .fetch_optional(self.db())
            .await?
            .ok_or(MISSING)?;
        let data: V = serde_json::from_str(&raw).map_err(|_| BAD)?;
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        if decision == "accepted"
            && self.snapshot(a, p, &data).await?["snapshot_id"] != data["snapshot_id"]
        {
            return Err(STALE);
        }
        if q("UPDATE proposals SET status=?,reason=?,revision=revision+1 WHERE project=? AND id=? AND revision=? AND status='pending'").bind(decision).bind(reason).bind(p).bind(id).bind(revision).execute(&mut *tx).await?.rows_affected()!=1{return Err(Fault(409,"revision_conflict"))}
        q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,?,?,?,?,?)").bind(now()).bind(&a.actor).bind(format!("proposal_{decision}")).bind(id).bind(p).bind(&a.session).bind(&a.request).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(json!({"proposal_id":id,"revision":revision+1,"status":decision}))
    }
    pub async fn link_task(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        self.check(a, p, "write").await?;
        let (issue, task, instance) = (req(v, "issue_id")?, req(v, "task")?, req(v, "instance")?);
        let external = format!("shnir/{instance}/{p}/{issue}");
        if q("SELECT 1 FROM issues WHERE project=? AND id=?")
            .bind(p)
            .bind(issue)
            .fetch_optional(self.db())
            .await?
            .is_none()
        {
            return Err(MISSING);
        }
        if q("INSERT INTO links VALUES(?,?,?,?) ON CONFLICT(project,issue) DO UPDATE SET task=excluded.task WHERE links.task=excluded.task AND links.external=excluded.external").bind(p).bind(issue).bind(&external).bind(task).execute(self.db()).await?.rows_affected()==0{return Err(Fault(409,"link_conflict"))}
        self.audit(a, "link_beads", p, issue).await?;
        Ok(json!({"external_ref":external,"task":task}))
    }
}
fn repeated(r: &RowData, sum: &str) -> Result<V> {
    if r.get::<&str, _>("checksum") != sum {
        return Err(Fault(409, "idempotency_conflict"));
    }
    Ok(json!({"proposal_id":r.get::<&str,_>("id")}))
}

fn path_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && shnir_core::scrub(s) == s
        && s.split('/').all(|c| id(c) && !c.starts_with('-'))
}
impl App {
    pub async fn publish_changes(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        self.check(a, p, "write").await?;
        let base = req(v, "base_build_id")?;
        let build = req(v, "build_id")?;
        let old = self.build_info(p, base).await?;
        let new = self.build_info(p, build).await?;
        let mut clean = vec![];
        for item in v["items"]
            .as_array()
            .filter(|x| x.len() <= 128)
            .ok_or(BAD)?
        {
            let root = req(item, "root")?;
            let status = req(item, "status")?;
            let module = item["module"].as_str().unwrap_or("");
            if !module.is_empty() && !id(module) {
                return Err(BAD);
            }
            let [Some(before), Some(after)] = [&old, &new].map(|b| {
                b["sources"]
                    .as_array()
                    .and_then(|l| l.iter().find(|s| s["root"] == root))
            }) else {
                return Err(BAD);
            };
            if !matches!(
                status,
                "changed" | "unchanged" | "unavailable" | "unrelated" | "binary" | "truncated"
            ) {
                return Err(BAD);
            }
            let path = item["path"].as_str().unwrap_or("");
            if (matches!(status, "changed" | "binary") || !path.is_empty()) && !path_ok(path) {
                return Err(BAD);
            }
            let same = ["kind", "instance", "port", "depot", "branch"]
                .iter()
                .all(|k| before[*k] == after[*k]);
            clean.push(json!({"root":root,"module":module,"path":path,"status":if same{status}else{"unrelated"}}))
        }
        q("INSERT OR REPLACE INTO changes VALUES(?,?,?,?)")
            .bind(p)
            .bind(base)
            .bind(build)
            .bind(json!(clean).to_string())
            .execute(self.db())
            .await?;
        self.audit(a, "publish_changes", p, build).await?;
        Ok(json!({"items":clean,"build_id":build,"base_build_id":base}))
    }
    async fn related(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        let base = req(v, "base_build_id")?;
        let build = req(v, "build_id")?;
        let old = self.build_info(p, base).await?;
        let new = self.build_info(p, build).await?;
        let raw: Option<String> =
            scalar("SELECT data FROM changes WHERE project=? AND base=? AND build=?")
                .bind(p)
                .bind(base)
                .bind(build)
                .fetch_optional(self.db())
                .await?;
        let mut items: Vec<V> = raw
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| BAD)?
            .unwrap_or_default();
        if let Some(event) = v["event_id"].as_str() {
            let e =
                Box::pin(self.op(a, "get_event", json!({"project_id":p,"event_id":event}))).await?;
            if e["build_id"] != build {
                return Err(BAD);
            }
            for item in &mut items {
                let file = item["path"]
                    .as_str()
                    .unwrap_or("")
                    .rsplit('/')
                    .next()
                    .unwrap_or("");
                if item["status"] == "changed"
                    && e["exception"]["frames"].as_array().is_some_and(|frames| {
                        frames.iter().any(|f| {
                            f["file"] == file
                                && (item["module"] == "" || f["module"] == item["module"])
                        })
                    })
                {
                    item["candidate"] = json!(true);
                    item["basis"] = json!("stack_filename");
                    item["event_id"] = json!(event)
                }
            }
        }
        Ok(
            json!({"items":items,"base_sources":old["sources"],"sources":new["sources"],"state":if raw.is_some(){"indexed"}else{"unavailable"}}),
        )
    }
}
