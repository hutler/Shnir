use super::*;
use sqlx::{QueryBuilder, Sqlite};
fn issue(r: &RowData) -> V {
    json!({"project_id":r.get::<&str,_>("project"),"issue_id":r.get::<&str,_>("id"),"title":r.get::<&str,_>("title"),"kind":r.get::<&str,_>("kind"),"severity":r.get::<&str,_>("severity"),"status":r.get::<&str,_>("status"),"count":r.get::<i64,_>("count"),"owner":r.get::<&str,_>("owner"),"revision":r.get::<i64,_>("revision"),"first_seen":r.get::<&str,_>("first_seen"),"last_seen":r.get::<&str,_>("last_seen"),"fix_build_id":r.get::<Option<String>,_>("fix")})
}
fn page(v: &V, seed: &str) -> Result<(usize, usize, String)> {
    let mut args = v.clone();
    args.as_object_mut().ok_or(BAD)?.remove("cursor");
    let key = hash(format!("{seed}|{args}"));
    let start = match v["cursor"].as_str() {
        Some(c) => {
            let (n, k) = c.split_once('.').ok_or(BAD)?;
            if k != key {
                return Err(Fault(410, "cursor_expired"));
            }
            n.parse::<u32>().map_err(|_| BAD)? as usize
        }
        None => 0,
    };
    Ok((start, v["limit"].as_u64().unwrap_or(50) as usize, key))
}
fn list(mut items: Vec<V>, start: usize, limit: usize, key: &str) -> V {
    let next = (items.len() > limit).then(|| format!("{}.{key}", start + limit));
    items.truncate(limit);
    json!({"items":items,"next_cursor":next})
}
impl App {
    pub async fn op(&self, a: &Actor, name: &str, v: V) -> Result<V> {
        if !shnir_protocol::valid(name, &v, false) {
            return Err(BAD);
        }
        let p = v["project_id"].as_str().unwrap_or("");
        if !p.is_empty() {
            self.check(a, p, "read").await?
        }
        if !a.permitted(name) {
            return Err(DENY);
        }
        let generation: Option<i64> = scalar("SELECT generation FROM projects WHERE id=?")
            .bind(p)
            .fetch_optional(self.db())
            .await?;
        let seed = format!("{}|{}|{}|{generation:?}", a.actor, a.role, name);
        let (start, limit, key) = if name == "wait_for_events" {
            (0, 0, String::new())
        } else {
            page(&v, &seed)?
        };
        let i = v["issue_id"].as_str().unwrap_or("");
        let mut out = match name {
            "get_build" => self.build_info(p, req(&v, "build_id")?).await?,
            "get_stacktrace" => self.trace(p, req(&v, "event_id")?).await?,
            "whoami" => a.access(),
            "capabilities" => {
                json!({"server_version":env!("CARGO_PKG_VERSION"),"api_version":1,"operations":OPS.iter().filter(|o|a.permitted(o["name"].as_str().unwrap_or_default())).map(|o|&o["name"]).collect::<Vec<_>>()})
            }
            "list_projects" => {
                let rows = q("SELECT * FROM projects WHERE ? OR id=? ORDER BY id LIMIT ? OFFSET ?")
                    .bind(a.role == "admin")
                    .bind(&a.project)
                    .bind((limit + 1) as i64)
                    .bind(start as i64)
                    .fetch_all(self.db())
                    .await?;
                list(rows.iter().map(|r|json!({"project_id":r.get::<&str,_>("id"),"name":r.get::<&str,_>("name"),"archived":r.get::<bool,_>("archived")})).collect(),start,limit,&key)
            }
            "list_issues" => {
                let mut b = QueryBuilder::<Sqlite>::new(
                    "SELECT * FROM issues i WHERE i.count>0 AND i.project=",
                );
                b.push_bind(p);
                for (k, col) in [("status", "status"), ("kind", "kind")] {
                    if let Some(s) = v[k].as_str() {
                        b.push(" AND i.").push(col).push("=").push_bind(s);
                    }
                }
                if let Some(s) = v["q"].as_str() {
                    b.push(" AND (instr(lower(title),lower(")
                        .push_bind(s)
                        .push("))>0 OR i.id=")
                        .push_bind(s)
                        .push(")");
                }
                if [
                    "environment",
                    "build_id",
                    "channel",
                    "module",
                    "source",
                    "from",
                    "to",
                    "tag",
                ]
                .iter()
                .any(|k| v.get(k).is_some())
                {
                    b.push(" AND EXISTS(SELECT 1 FROM events e WHERE e.project=i.project AND e.issue=i.id");
                    for (k, col) in [
                        ("environment", "json_extract(e.payload,'$.environment')"),
                        ("build_id", "json_extract(e.payload,'$.build_id')"),
                        ("channel", "json_extract(e.payload,'$.channel')"),
                        (
                            "module",
                            "coalesce(json_extract(e.payload,'$.exception.module'),json_extract(e.payload,'$.exception.frames[0].module'))",
                        ),
                        ("source", "e.trust"),
                    ] {
                        if let Some(s) = v[k].as_str() {
                            b.push(" AND ").push(col).push("=").push_bind(s);
                        }
                    }
                    for (k, cmp) in [("from", ">="), ("to", "<")] {
                        if let Some(s) = v[k].as_str() {
                            b.push(" AND julianday(e.occurred)")
                                .push(cmp)
                                .push("julianday(")
                                .push_bind(s)
                                .push(")");
                        }
                    }
                    if let Some(tag) = v["tag"].as_str() {
                        let (k, val) = tag.split_once(':').ok_or(BAD)?;
                        b.push(
                            " AND EXISTS(SELECT 1 FROM json_each(e.payload,'$.tags') WHERE key=",
                        )
                        .push_bind(k)
                        .push(" AND value=")
                        .push_bind(val)
                        .push(")");
                    }
                    b.push(")");
                }
                b.push(" ORDER BY last_seen DESC,id LIMIT ")
                    .push_bind((limit + 1) as i64)
                    .push(" OFFSET ")
                    .push_bind(start as i64);
                let rows = b.build().fetch_all(self.db()).await?;
                list(rows.iter().map(issue).collect(), start, limit, &key)
            }
            "get_issue" | "list_events" => {
                let mut item = issue(
                    &q("SELECT * FROM issues WHERE project=? AND id=?")
                        .bind(p)
                        .bind(i)
                        .fetch_optional(self.db())
                        .await?
                        .ok_or(MISSING)?,
                );
                let rows=q("SELECT id,occurred,state,json_extract(payload,'$.build_id') build,json_extract(payload,'$.environment') env FROM events WHERE project=? AND issue=? ORDER BY occurred DESC,id LIMIT ? OFFSET ?").bind(p).bind(i).bind((limit+1) as i64).bind(start as i64).fetch_all(self.db()).await?;
                let events=list(rows.iter().map(|r|json!({"event_id":r.get::<&str,_>("id"),"occurred_at":r.get::<&str,_>("occurred"),"state":r.get::<&str,_>("state"),"build_id":r.get::<Option<String>,_>("build"),"environment":r.get::<Option<String>,_>("env")})).collect(),start,limit,&key);
                if name == "list_events" {
                    events
                } else {
                    item["events"] = events["items"].clone();
                    item["potask"] = self.qa_link(p, i, &item).await?;
                    let rows=q("SELECT * FROM history WHERE project=? AND issue=? ORDER BY rowid DESC LIMIT 50").bind(p).bind(i).fetch_all(self.db()).await?;
                    item["history"]=V::Array(rows.iter().map(|r|json!({"actor_id":r.get::<&str,_>("actor"),"at":r.get::<&str,_>("at"),"status":r.get::<&str,_>("status"),"owner":r.get::<&str,_>("owner")})).collect());
                    item
                }
            }
            "get_event" | "get_breadcrumbs" | "get_context" => {
                let event_id = if let Some(e) = v["event_id"].as_str() {
                    e.to_owned()
                } else {
                    scalar("SELECT id FROM events WHERE project=? AND issue=? AND payload IS NOT NULL ORDER BY (trust='trusted' AND state='complete') DESC,occurred DESC,id LIMIT 1").bind(p).bind(i).fetch_optional(self.db()).await?.ok_or(MISSING)?
                };
                let r = q("SELECT * FROM events WHERE project=? AND id=?")
                    .bind(p)
                    .bind(&event_id)
                    .fetch_optional(self.db())
                    .await?
                    .ok_or(MISSING)?;
                let group = r.get::<Option<&str>, _>("issue");
                if !i.is_empty() && group != Some(i) {
                    return Err(MISSING);
                }
                let mut data: V = serde_json::from_str(
                    r.get::<Option<&str>, _>("payload")
                        .ok_or(Fault(410, "expired"))?,
                )
                .map_err(|_| BAD)?;
                let source = r.get::<&str, _>("trust");
                if data["kind"] == "feedback" && r.get::<i64, _>("accepted") <= now() - 2592000 {
                    return Err(Fault(410, "expired"));
                }
                if data["kind"] != "feedback" {
                    let tr = self.trace(p, &event_id).await?;
                    if tr["version"] != 0 || data["kind"] == "crash" {
                        diagnostics::enrich(&mut data, &tr);
                        data["trace"] = tr;
                    }
                    if let Some(b) = data["build_id"].as_str()
                        && let Ok(build) = self.build_info(p, b).await
                    {
                        data["build"] = build
                    }
                }
                if a.role == "agent" && data["kind"] == "feedback" {
                    data["message"] = V::Null;
                    data["exception"] = V::Null;
                    data["reason"] = V::Null;
                    data["tags"] = json!({});
                    data["breadcrumbs"] = json!([]);
                }
                if data["kind"] == "performance" {
                    let bins: [u64; 17] =
                        serde_json::from_value(data["performance"]["bins"].clone())
                            .map_err(|_| BAD)?;
                    data["frame_summary"] = shnir_core::frame_summary(&bins);
                }
                let crumbs = data["breadcrumbs"].as_array().cloned().unwrap_or_default();
                if name == "get_context" {
                    let rev: i64 = scalar("SELECT revision FROM issues WHERE project=? AND id=?")
                        .bind(p)
                        .bind(i)
                        .fetch_one(self.db())
                        .await?;
                    data["issue_revision"] = json!(rev);
                    context(&v, &data, source, start, &key)?
                } else if name == "get_breadcrumbs" {
                    json!({"event_id":event_id,"project_id":p,"breadcrumbs":crumbs})
                } else {
                    data["project_id"] = json!(p);
                    data["issue_id"] = json!(group);
                    data["state"] = json!(r.get::<&str, _>("state"));
                    data["source"] = json!(source);
                    data["grouping"] = json!({"version":1,"basis":shnir_core::grouping(&data).1});
                    let rows = q("SELECT * FROM files WHERE project=? AND id=? ORDER BY fid")
                        .bind(p)
                        .bind(&event_id)
                        .fetch_all(self.db())
                        .await?;
                    data["attachments"]=V::Array(rows.iter().map(|f|json!({"file_id":f.get::<&str,_>("fid"),"kind":f.get::<&str,_>("kind"),"state":f.get::<&str,_>("state"),"size":f.get::<i64,_>("size")})).collect());
                    data
                }
            }
            "get_hardware_groups" => self.hardware_groups(p, &v).await?,
            "get_crash_statistics"
            | "compare_builds"
            | "get_regressions"
            | "verify_fix"
            | "list_alerts" => self.release_op(p, name, &v).await?,
            _ => self.investigate(a, p, name, &v).await?,
        };
        out["schema_version"] = json!(1);
        if !shnir_protocol::valid(name, &out, true) {
            return Err(Fault(500, "contract_mismatch"));
        }
        if a.role == "agent" && out.to_string().len() > 65536 {
            return Err(Fault(413, "use_smaller_page"));
        }
        if a.role == "agent" {
            let subject = v["event_id"]
                .as_str()
                .or_else(|| v["build_id"].as_str())
                .unwrap_or(i);
            self.audit(a, name, p, subject).await?;
        }
        Ok(out)
    }
}
fn context(args: &V, v: &V, source: &str, start: usize, key: &str) -> Result<V> {
    let limit = args["max_bytes"].as_u64().unwrap_or(16384) as usize;
    let mut missing = vec![];
    let mut facts = vec![(
        "summary",
        json!({"kind":v["kind"],"type":v["exception"]["type"],"time":v["occurred_at"],"build_id":v["build_id"]}),
    )];
    if let Some(status) = v["trace"]["status"].as_str() {
        if v["trace"]["stack_complete"] == false {
            missing.push("stack_incomplete")
        }
        if status != "complete" {
            missing.push(v["trace"]["reason"].as_str().unwrap_or(status));
        }
        facts.push(("stack",json!({"version":v["trace"]["version"],"stack_complete":v["trace"]["stack_complete"],"status":status,"reason":v["trace"]["reason"],"recommendation":v["trace"]["recommendation"]})));
    }
    if !v["build"].is_null() {
        let b = &v["build"];
        facts.push(("build",json!({"ci":b["ci"],"package":b["package"],"sources":b["sources"],"channel":b["channel"],"run_url":b["run_url"]})));
        if b["sources"].as_array().is_none_or(Vec::is_empty) {
            missing.push("no_revision")
        }
        if b["has_lode"] == false {
            missing.push("no_lode_revision")
        }
        if b["channel"].is_null() {
            missing.push("no_channel")
        }
    } else if !v["build_id"].is_null() {
        missing.push("build_unregistered")
    }
    if v["game"].is_object() {
        facts.push(("game", v["game"].clone()));
    }
    if v["kind"] == "hang" && v["episode_id"].is_string() {
        facts.push((
            "heartbeat",
            json!({"episode_id":v["episode_id"],"signal":"suspected_hang"}),
        ));
    }
    if v["component"] == "unreal"
        && v["event_id"]
            .as_str()
            .is_some_and(|s| s.starts_with("ue-UECC-Windows-"))
    {
        let t = &v["tags"];
        if t["ue_compatibility"] != "recognized" {
            missing.push("ue_version_unverified")
        }
        facts.push(("unreal",json!({"classification":v["kind"],"engine_version":t["ue_version"],"compatibility":t["ue_compatibility"],"map":t["ue_map"],"build_id":v["build_id"],"source":"crash_report_client","log_levels":t["ue_log_levels"]})));
    }
    let frames = v["exception"]["frames"].as_array();
    if frames.is_none_or(Vec::is_empty) {
        missing.push("no_stack")
    }
    if v["build_id"].is_null() {
        missing.push("no_build")
    }
    if source != "trusted" {
        missing.push("unverified_source")
    }
    for f in frames.into_iter().flatten() {
        facts.push(("frame", f.clone()))
    }
    for b in v["breadcrumbs"].as_array().into_iter().flatten() {
        facts.push(("breadcrumb", b.clone()))
    }
    let snapshot = hash(format!(
        "v2|{}|{}|{v}",
        args["project_id"], args["issue_id"]
    ));
    let mut out = json!({"schema_version":1,"snapshot_id":snapshot,"event_id":v["event_id"],"issue_id":args["issue_id"],"project_id":args["project_id"],"facts":[],"missing":missing,"truncated":false,"next_cursor":null,"next_operations":["get_issue","get_event"]});
    if !v["trace"].is_null() {
        out["next_operations"] = json!(["get_stacktrace", "get_build"])
    }
    let mut used = out.to_string().len() + 90;
    let mut n = start;
    let mut per = [0; 2];
    for (kind, val) in facts.iter().skip(start) {
        let idx = usize::from(*kind == "breadcrumb");
        if *kind != "summary" && per[idx] >= 20 {
            break;
        }
        let mut fact = json!({"ref":format!("f{n}"),"source":kind,"trust":source,"value":val});
        let mut size = fact.to_string().len() + 1;
        if used + size > limit {
            if n != start {
                break;
            }
            fact["value"] = json!({"omitted":"oversize"});
            size = fact.to_string().len() + 1;
        }
        if *kind != "summary" {
            per[idx] += 1;
        }
        used += size;
        out["facts"].as_array_mut().ok_or(BAD)?.push(fact);
        n += 1;
    }
    if n < facts.len() {
        out["truncated"] = json!(true);
        out["next_cursor"] = json!(format!("{n}.{key}"));
    }
    Ok(out)
}
