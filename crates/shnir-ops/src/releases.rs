use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
struct Counts {
    n: i64,
    c: i64,
    k: i64,
    pending: i64,
}
impl Counts {
    fn add(&mut self, crash: bool, clean: bool, pending: bool) {
        self.n += 1;
        if crash {
            self.c += 1
        } else if clean {
            self.k += 1
        } else if pending {
            self.pending += 1
        }
    }
    fn metrics(&self, policy: &V, trusted: bool) -> V {
        let d = self.c + self.k;
        let percent = |count: i64, total: i64| {
            if total > 0 {
                Some(100. * count as f64 / total as f64)
            } else {
                None
            }
        };
        let stability = percent(self.k, d);
        let coverage = percent(d, self.n);
        let minimum = policy["min_known"].as_i64().unwrap_or(100).max(1);
        let required = policy["min_coverage"].as_f64().unwrap_or(95.);
        let threshold = policy["min_stability"].as_f64().unwrap_or(99.);
        let enough = trusted && d >= minimum && coverage.is_some_and(|c| c >= required);
        let qa = if !enough {
            "unknown"
        } else if stability.is_some_and(|s| s >= threshold) {
            "pass"
        } else {
            "fail"
        };
        json!({"started":self.n,"crashed":self.c,"clean":self.k,"known":d,"unknown":self.n-d-self.pending,"pending":self.pending,"stability":stability,"coverage":coverage,"recommendation":qa,"thresholds":{"min_known":minimum,"min_coverage":required,"min_stability":threshold}})
    }
}
#[test]
fn missing_denominators_are_distinct_from_zero_coverage() {
    let mut counts = Counts::default();
    let empty = counts.metrics(&V::Null, true);
    assert!(empty["stability"].is_null() && empty["coverage"].is_null());
    counts.add(false, false, true);
    let pending = counts.metrics(&V::Null, true);
    assert!(pending["stability"].is_null());
    assert_eq!(pending["coverage"], 0.0);
    assert_eq!(pending["recommendation"], "unknown");
}

pub(super) fn date(v: &V, k: &str) -> Result<Option<String>> {
    v[k].as_str()
        .map(|s| {
            DateTime::parse_from_rfc3339(s)
                .map(|d| d.to_utc().to_rfc3339_opts(SecondsFormat::Millis, true))
                .map_err(|_| BAD)
        })
        .transpose()
}
#[derive(Default)]
struct Sample {
    total: Counts,
    days: BTreeMap<String, Counts>,
    builds: BTreeMap<String, Counts>,
    issues: BTreeSet<String>,
    events: BTreeMap<String, String>,
    incomplete: bool,
}
impl App {
    async fn sample(&self, p: &str, v: &V, build: Option<&str>, policy: &V) -> Result<Sample> {
        let from = date(v, "from")?;
        let to = date(v, "to")?;
        if from.is_some() && to.is_some() && from >= to {
            return Err(BAD);
        }
        let mut sample = Sample::default();
        let timeout = policy["pending_seconds"]
            .as_i64()
            .unwrap_or(86400)
            .clamp(0, 604800);
        let cutoff = (Utc::now() - chrono::Duration::seconds(timeout))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        // Rank before applying filters: a repeated start cannot move a cohort.
        let rows=q(r#"WITH sessions AS (
 SELECT id,occurred,json_extract(payload,'$.session_id') sid,json_extract(payload,'$.build_id') build,
 json_extract(payload,'$.environment') env,json_extract(payload,'$.channel') channel,
 row_number() OVER (PARTITION BY json_extract(payload,'$.session_id') ORDER BY occurred,id) rn
 FROM events WHERE project=?1 AND trust=?2 AND payload IS NOT NULL AND json_valid(payload) AND json_extract(payload,'$.kind')='session_start'
 ), cohort AS (
 SELECT * FROM sessions WHERE rn=1 AND (?3 IS NULL OR build=?3) AND (?4 IS NULL OR env=?4)
 AND (?5 IS NULL OR channel=?5) AND (?6 IS NULL OR occurred>=?6) AND (?7 IS NULL OR occurred<?7)
 )
 SELECT s.sid,s.build,s.occurred,max(coalesce(json_extract(e.payload,'$.kind')='session_end',0)) clean,
 max(coalesce(json_extract(e.payload,'$.kind')='crash',0)) crash,
 group_concat(CASE WHEN json_extract(e.payload,'$.kind')='crash' THEN coalesce(e.issue,'?')||':'||e.id END) hits
 FROM cohort s LEFT JOIN events e ON e.project=?1 AND e.trust=?2 AND e.payload IS NOT NULL AND json_valid(e.payload)
 AND json_extract(e.payload,'$.session_id')=s.sid AND json_extract(e.payload,'$.build_id')=s.build
 AND json_extract(e.payload,'$.environment')=s.env GROUP BY s.sid,s.build,s.occurred"#)
 .bind(p).bind(v["source"].as_str().unwrap_or("trusted")).bind(build).bind(v["environment"].as_str()).bind(v["channel"].as_str()).bind(from).bind(to).fetch_all(self.db()).await?;
        for r in rows {
            let (crash, clean) = (r.get::<bool, _>("crash"), r.get::<bool, _>("clean"));
            let start = r.get::<&str, _>("occurred");
            let pending = start > cutoff.as_str();
            sample.total.add(crash, clean, pending);
            sample
                .days
                .entry(start[..10].to_string())
                .or_default()
                .add(crash, clean, pending);
            sample
                .builds
                .entry(r.get("build"))
                .or_default()
                .add(crash, clean, pending);
            if let Some(hits) = r.get::<Option<String>, _>("hits") {
                for hit in hits.split(',') {
                    if let Some((issue, event)) = hit.split_once(':') {
                        if issue == "?" {
                            sample.incomplete = true;
                            continue;
                        }
                        sample.issues.insert(issue.into());
                        sample.events.insert(issue.into(), event.into());
                    }
                }
            }
        }
        Ok(sample)
    }
    pub(crate) async fn release_op(&self, p: &str, name: &str, v: &V) -> Result<V> {
        if name == "list_alerts" {
            let rows = q(
                "SELECT * FROM notifications WHERE project=? ORDER BY at DESC,rowid DESC LIMIT 50",
            )
            .bind(p)
            .fetch_all(self.db())
            .await?;
            return Ok(
                json!({"items":rows.iter().map(|r|json!({"id":r.get::<&str,_>("id"),"at":stamp(r.get("at")),"rule":r.get::<&str,_>("rule"),"attempts":r.get::<i64,_>("attempts"),"status":r.get::<&str,_>("status"),"error":r.get::<Option<String>,_>("error"),"body":serde_json::from_str::<V>(r.get("body")).ok()})).collect::<Vec<_>>()}),
            );
        }
        let policy = self.policy(p)?;
        let rules = &policy["qa"];
        for name in ["min_coverage", "min_stability"] {
            if let Some(value) = rules.get(name)
                && !value.as_f64().is_some_and(|x| (0.0..=100.0).contains(&x))
            {
                return Err(Fault(422, "invalid_qa_policy"));
            }
        }
        let trusted = v["source"] != "client";
        let build = v["build_id"].as_str();
        let current = self.sample(p, v, build, rules).await?;
        let summary = current.total.metrics(rules, trusted);
        let mut result = json!({"algorithm":1,"filters":v,"source":if trusted{"trusted"}else{"client"},"summary":summary,"pending_analysis":current.incomplete});
        if name == "get_crash_statistics" {
            let mut items = vec![];
            let mut builds = current.builds;
            if let Some(b) = build {
                builds.entry(b.into()).or_default();
            } else {
                for b in scalar::<_, String>(
                    "SELECT id FROM builds WHERE project=? ORDER BY rowid DESC LIMIT 50",
                )
                .bind(p)
                .fetch_all(self.db())
                .await?
                {
                    builds.entry(b).or_default();
                }
            }
            result["truncated"] = json!(builds.len() > 50 || current.days.len() > 31);
            for (id, m) in builds.iter().rev().take(50) {
                let mut row = m.metrics(rules, trusted);
                row["build_id"] = json!(id);
                if let Ok(b) = self.build_info(p, id).await {
                    row["release"] = b["release"].clone()
                }
                items.push(row);
            }
            result["items"] = json!(items);
            result["trend"] = json!(
                current
                    .days
                    .iter()
                    .rev()
                    .take(31)
                    .rev()
                    .map(|(day, c)| json!({"day":day,"metrics":c.metrics(rules,trusted)}))
                    .collect::<Vec<_>>()
            );
            return Ok(result);
        }
        let base = req(v, "base_build_id")?;
        let target = req(v, "build_id")?;
        if base == target {
            return Err(BAD);
        }
        let prev = self.build_info(p, base).await?;
        let next = self.build_info(p, target).await?;
        let prior = self.sample(p, v, Some(base), rules).await?;
        result["baseline_pending_analysis"] = json!(prior.incomplete);
        result["before"] = prior.total.metrics(rules, trusted);
        result["after"] = summary;
        result["shared"] = json!(
            prior
                .issues
                .intersection(&current.issues)
                .take(100)
                .collect::<Vec<_>>()
        );
        let mut new = vec![];
        let mut returned = vec![];
        for i in current.issues.iter().take(100) {
            let status: Option<String> =
                scalar("SELECT status FROM issues WHERE project=? AND id=?")
                    .bind(p)
                    .bind(i)
                    .fetch_optional(self.db())
                    .await?;
            if status.as_deref() == Some("Regressed") {
                returned.push(i)
            } else if !prior.issues.contains(i) {
                new.push(i)
            }
        }
        result["new"] = json!(new);
        result["regressions"] = json!(returned);
        result["truncated"] = json!(current.issues.len() > 100);
        if name == "verify_fix" {
            let issue = req(v, "issue_id")?;
            if q("SELECT 1 FROM issues WHERE project=? AND id=?")
                .bind(p)
                .bind(issue)
                .fetch_optional(self.db())
                .await?
                .is_none()
            {
                return Err(MISSING);
            }
            if let Some(proposal)=v["proposal_id"].as_str() && q("SELECT 1 FROM proposals WHERE project=? AND issue=? AND id=? AND status='accepted'").bind(p).bind(issue).bind(proposal).fetch_optional(self.db()).await?.is_none(){return Err(MISSING)}
            let outcome = if !trusted || !prior.issues.contains(issue) {
                "inconclusive"
            } else if current.issues.contains(issue) {
                "reproduced"
            } else if current.incomplete
                || result["after"]["recommendation"] == "unknown"
                || prev["platform"] != next["platform"]
            {
                "inconclusive"
            } else {
                "not_observed"
            };
            result["outcome"] = json!(outcome);
            result["event_id"] = json!(current.events.get(issue));
            result["baseline_event_id"] = json!(prior.events.get(issue));
            result["baseline_sources"] = prev["sources"].clone();
            result["baseline_ci"] = prev["ci"].clone();
            result["run_url"] = next["run_url"].clone();
            result["proposal_id"] = v["proposal_id"].clone();
            result["sources"] = next["sources"].clone();
            result["ci"] = next["ci"].clone();
        }
        result["snapshot_id"] = json!(hash(result.to_string()));
        Ok(result)
    }
    async fn notify(
        &self,
        p: &str,
        rule: &str,
        value: &str,
        body: V,
        destination: Option<&str>,
    ) -> Result<()> {
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let changed=q("INSERT INTO rule_state VALUES(?,?,?) ON CONFLICT(project,rule) DO UPDATE SET value=excluded.value WHERE value<>excluded.value").bind(p).bind(rule).bind(value).execute(&mut *tx).await?.rows_affected();
        if changed > 0 && value != "pass" && value != "unknown" {
            let id = uid();
            let data = json!({"schema_version":1,"alert_id":id,"project_id":p,"rule":rule,"value":value,"details":body});
            q("INSERT INTO notifications(id,project,rule,body,at,due,status,destination) VALUES(?,?,?,?,unixepoch(),0,?,?)").bind(id).bind(p).bind(rule).bind(data.to_string()).bind(if destination.is_some(){"pending"}else{"local"}).bind(destination).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub async fn alerts_tick(&self) -> Result<()> {
        if !self.store.root.join("integrations.json").is_file() {
            return Ok(());
        }
        for p in scalar::<_, String>("SELECT id FROM projects WHERE archived=0")
            .fetch_all(self.db())
            .await?
        {
            let policy = self.policy(&p)?;
            let Some(alert) = policy.get("alerts") else {
                continue;
            };
            let destination = alert["webhook"]["url"].as_str().map(hash);
            if let Some(filters) = alert["cohort"].as_object() {
                let mut v = V::Object(filters.clone());
                v["project_id"] = json!(p);
                v["source"] = json!("trusted");
                if shnir_protocol::valid("get_crash_statistics", &v, false) {
                    let result = self.release_op(&p, "get_crash_statistics", &v).await?;
                    let rule = format!("qa-{}", &hash(v.to_string())[..12]);
                    self.notify(
                        &p,
                        &rule,
                        result["summary"]["recommendation"].as_str().ok_or(BAD)?,
                        json!({"summary":result["summary"],"cohort":v}),
                        destination.as_deref(),
                    )
                    .await?;
                }
            }
            if alert["issues"] == true {
                let rows = q("SELECT id,status FROM issues WHERE project=? AND (status='Regressed' OR (severity='fatal' AND status='New')) AND count>0")
                    .bind(&p).fetch_all(self.db()).await?;
                for r in rows {
                    let id = r.get::<&str, _>("id");
                    self.notify(
                        &p,
                        &format!("issue-{id}"),
                        r.get("status"),
                        json!({"issue_id":id}),
                        destination.as_deref(),
                    )
                    .await?;
                }
            }
            let Some(destination) = destination else {
                continue;
            };
            let cfg = &alert["webhook"];
            let Ok((client, url)) = crate::analysis::endpoint(cfg, false) else {
                continue;
            };
            let rows=q("SELECT id,body,attempts FROM notifications WHERE project=? AND status='pending' AND destination=? AND due<=unixepoch() ORDER BY due LIMIT 8").bind(&p).bind(destination).fetch_all(self.db()).await?;
            for r in rows {
                let id = r.get::<&str, _>("id");
                let sent = client
                    .post(url.clone())
                    .header("idempotency-key", id)
                    .header("content-type", "application/json")
                    .body(r.get::<String, _>("body"))
                    .send()
                    .await;
                let attempts = r.get::<i64, _>("attempts") + 1;
                let (status, error, wait) = match sent {
                    Ok(res) if res.status().is_success() => ("delivered", None, 0),
                    other => {
                        let delay = other
                            .as_ref()
                            .ok()
                            .and_then(|r| {
                                r.headers()
                                    .get("retry-after")?
                                    .to_str()
                                    .ok()?
                                    .parse::<i64>()
                                    .ok()
                            })
                            .unwrap_or(1 << attempts)
                            .clamp(1, 86400);
                        (
                            if attempts >= 6 { "failed" } else { "pending" },
                            Some(
                                other
                                    .map(|r| r.status().as_u16().to_string())
                                    .unwrap_or_else(|_| "unavailable".into()),
                            ),
                            delay,
                        )
                    }
                };
                q("UPDATE notifications SET attempts=?,status=?,error=?,due=unixepoch()+? WHERE id=?").bind(attempts).bind(status).bind(error).bind(wait).bind(id).execute(self.db()).await?;
            }
        }
        Ok(())
    }
}
