//! Explicit import of an operator-reviewed POTaskUHA qa.get snapshot.
//! No URLs, credentials, user descriptions or device names are persisted.
use super::*;
const MISMATCH: Fault = Fault(409, "qa_package_mismatch");
const CONFLICT: Fault = Fault(409, "qa_revision_conflict");

fn verify_package(candidate: &V, build: &V) -> Result<()> {
    let ci = &build["ci"];
    if ci["provider"] != "smelter"
        || candidate["origin"] != "smelter"
        || candidate["quality"] != "confirmed"
        || ["instance", "project", "run_id", "attempt_id"]
            .iter()
            .any(|k| !ci[*k].is_string() || candidate[*k] != ci[*k])
        || candidate["platform"] != build["platform"]
        || !build["package"]["sha256"].is_string()
        || ["sha256", "size", "name"]
            .iter()
            .any(|k| candidate["package"][*k] != build["package"][*k])
    {
        return Err(MISMATCH);
    }
    let mut sources = candidate["sources"].as_array().ok_or(MISMATCH)?.clone();
    let expected = build["sources"].as_array().ok_or(MISMATCH)?;
    if expected.is_empty() || sources.len() != expected.len() {
        return Err(MISMATCH);
    }
    for src in expected {
        let n = sources
            .iter()
            .position(|s| {
                s["kind"] == src["kind"]
                    && match src["kind"].as_str() {
                        Some("git") => s["oid"] == src["commit"],
                        Some("lode") => {
                            src["shelf_id"].is_null()
                                && s["shelf_id"].is_null()
                                && ["instance", "depot", "branch", "revision"]
                                    .iter()
                                    .all(|k| s[*k] == src[*k])
                        }
                        _ => false,
                    }
            })
            .ok_or(MISMATCH)?;
        sources.remove(n);
    }
    Ok(())
}

fn project_qa(qa: &V, instance: &str, p: &str, i: &str, build: &V) -> Result<V> {
    let task = req(qa, "task_id")?;
    let revision = qa["revision"].as_i64().filter(|n| *n > 0).ok_or(BAD)?;
    let mut incidents = qa["incidents"].as_array().ok_or(BAD)?.iter().filter(|r| {
        r["instance"] == instance && r["project"] == p && r["issue_id"] == i && r["task_id"] == task
    });
    let link = incidents.next().ok_or(Fault(409, "incident_mismatch"))?;
    if incidents.next().is_some() {
        return Err(BAD);
    }
    let key = req(link, "task_key")?;
    let cycle = req(qa, "cycle_id")?;
    let candidate = req(qa, "candidate_id")?;
    if qa["candidate"]["id"] != candidate {
        return Err(MISMATCH);
    }
    verify_package(&qa["candidate"], build)?;
    let profile = req(qa, "profile").map_err(|_| Fault(422, "qa_profile_required"))?;
    let required: &[&str] = match profile {
        "standard" => &["manual"],
        "logic" => &["automation"],
        "animation" => &["automation", "gpu"],
        "camera" => &["manual", "gpu"],
        "graphics" => &["gpu"],
        _ => return Err(BAD),
    };
    let mut verdicts = qa["verdicts"]
        .as_array()
        .ok_or(BAD)?
        .iter()
        .filter(|r| r["cycle_id"] == cycle);
    let verdict = verdicts.next();
    if verdicts.next().is_some() {
        return Err(BAD);
    }
    let mut outcome = "awaiting_qa";
    let mut verdict_id = None;
    if let Some(v) = verdict {
        if v["candidate_id"] != candidate || v["candidate"]["id"] != candidate {
            return Err(MISMATCH);
        }
        verify_package(&v["candidate"], build)?;
        verdict_id = Some(req(v, "id")?);
        outcome = match v["result"].as_str() {
            Some("passed") => "passed",
            Some("failed") => "failed",
            _ => return Err(BAD),
        };
    }
    let mut checks = std::collections::BTreeMap::new();
    for check in verdict.unwrap_or(qa)["checks"].as_array().ok_or(BAD)? {
        let kind = req(check, "kind")?;
        let result = req(check, "result")?;
        if check["profile"] != profile
            || !required.contains(&kind)
            || !matches!(result, "passed" | "failed")
            || checks.insert(kind, result).is_some()
        {
            return Err(BAD);
        }
        if kind == "gpu"
            && (!check["device"]
                .as_str()
                .is_some_and(shnir_protocol::gpu_device)
                || !matches!(
                    check["graphics_api"].as_str(),
                    Some(
                        "D3D11" | "D3D12" | "Vulkan" | "Metal" | "OpenGL" | "OpenGL ES" | "WebGPU"
                    )
                ))
        {
            return Err(Fault(422, "gpu_evidence_missing"));
        }
    }
    if outcome == "passed" && !required.iter().all(|k| checks.get(k) == Some(&"passed"))
        || outcome == "failed" && !checks.values().any(|&v| v == "failed")
    {
        return Err(Fault(422, "qa_checks_incomplete"));
    }
    Ok(
        json!({"schema_version":1,"task_id":task,"task_key":key,"instance":instance,"revision":revision,
        "cycle_id":cycle,"candidate_id":candidate,"verdict_id":verdict_id,"result":outcome,"profile":profile,
        "checks":checks,"required":required,"build_id":build["build_id"],"ci":build["ci"],
        "sha256":build["package"]["sha256"],"platform":build["platform"]}),
    )
}
impl App {
    pub(crate) async fn qa_link(&self, p: &str, i: &str, issue: &V) -> Result<V> {
        let rows=q("SELECT data FROM qa_imports WHERE project=? AND issue=? ORDER BY revision DESC LIMIT 10")
            .bind(p).bind(i).fetch_all(self.db()).await?;
        let mut history = rows
            .iter()
            .map(|r| serde_json::from_str::<V>(r.get("data")))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| BAD)?;
        if history.is_empty() {
            return Ok(V::Null);
        }
        let mut current = history.remove(0);
        current["previous"] = json!(history);
        current["recheck"] = json!(issue["status"] == "Regressed");
        Ok(current)
    }
    pub async fn potask(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        self.check(a, p, "write").await?;
        let i = req(v, "issue_id")?;
        let b = req(v, "build_id")?;
        let build = self.build_info(p, b).await?;
        let data = project_qa(&v["qa"], req(v, "instance")?, p, i, &build)?;
        let task = req(&data, "task_id")?;
        let cycle = req(&data, "cycle_id")?;
        let rev = data["revision"].as_i64().ok_or(BAD)?;
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let issue =
            q("SELECT status,revision,owner FROM issues WHERE project=? AND id=? AND count>0")
                .bind(p)
                .bind(i)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(MISSING)?;
        let old = issue.get::<&str, _>("status");
        let revision = issue.get::<i64, _>("revision");
        let previous=q("SELECT revision,task,cycle,data FROM qa_imports WHERE project=? AND issue=? ORDER BY revision DESC LIMIT 1")
            .bind(p).bind(i).fetch_optional(&mut *tx).await?;
        if let Some(row) = previous {
            let last = row.get::<i64, _>("revision");
            let prior: V = serde_json::from_str(row.get("data")).map_err(|_| BAD)?;
            if row.get::<&str, _>("task") != task
                || prior["instance"] != data["instance"]
                || prior["task_key"] != data["task_key"]
                || last > rev
            {
                return Err(CONFLICT);
            }
            if prior == data
                || (row.get::<&str, _>("cycle") == cycle && prior["result"] != "awaiting_qa")
            {
                let mut same = data.clone();
                same["revision"] = prior["revision"].clone();
                if same != prior {
                    return Err(CONFLICT);
                }
                return Ok(json!({"repeated":true,"status":old,"qa":prior}));
            }
            if last == rev
                || (row.get::<&str, _>("cycle") == cycle
                    && (prior["candidate_id"] != data["candidate_id"] || prior["build_id"] != b))
            {
                return Err(CONFLICT);
            }
        }
        // Once a different cycle has been imported, a replay cannot resurrect an older cycle.
        if q("SELECT 1 FROM qa_imports WHERE project=? AND issue=? AND cycle=? AND revision < (SELECT max(revision) FROM qa_imports WHERE project=? AND issue=? AND cycle<>?)")
            .bind(p).bind(i).bind(cycle).bind(p).bind(i).bind(cycle).fetch_optional(&mut *tx).await?.is_some() {
            return Err(CONFLICT);
        }
        let status = match data["result"].as_str() {
            Some("passed") => "Resolved",
            Some("failed") => "Open",
            _ => "Investigating",
        };
        if !shnir_core::transition(old, status) {
            return Err(Fault(409, "issue_transition_required"));
        }
        let plan = hash(format!("potask-v1|{}|{p}|{i}|{revision}|{data}", a.digest));
        if v["approve"].is_null() {
            return Ok(
                json!({"plan_id":plan,"issue_id":i,"revision":revision,"status":old,"next_status":status,"qa":data}),
            );
        }
        if v["approve"] != plan {
            return Err(Fault(409, "stale_plan"));
        }
        q("INSERT INTO qa_imports VALUES(?,?,?,?,?,?,?)")
            .bind(p)
            .bind(i)
            .bind(task)
            .bind(rev)
            .bind(cycle)
            .bind(data.to_string())
            .bind(plan)
            .execute(&mut *tx)
            .await?;
        let passed = status == "Resolved";
        q("UPDATE issues SET status=?,revision=revision+1,closed=?,fix=? WHERE project=? AND id=?")
            .bind(status)
            .bind(passed.then(now))
            .bind(passed.then_some(b))
            .bind(p)
            .bind(i)
            .execute(&mut *tx)
            .await?;
        q("INSERT INTO history VALUES(?,?,?,?,?,?)")
            .bind(p)
            .bind(i)
            .bind(&a.actor)
            .bind(status)
            .bind(instant())
            .bind(issue.get::<&str, _>("owner"))
            .execute(&mut *tx)
            .await?;
        q("UPDATE projects SET generation=generation+1 WHERE id=?")
            .bind(p)
            .execute(&mut *tx)
            .await?;
        q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,?,?,?,?,?)")
            .bind(now()).bind(&a.actor).bind("potask_qa").bind(i).bind(p).bind(&a.session).bind(&a.request).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(json!({"issue_id":i,"status":status,"revision":revision+1,"qa":data}))
    }
}
