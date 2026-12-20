use super::*;
use std::path::Path;
use tokio::fs;

fn only(v: &V, keys: &[&str]) -> Result<()> {
    if v.as_object()
        .ok_or(BAD)?
        .keys()
        .any(|k| !keys.contains(&k.as_str()))
    {
        return Err(BAD);
    }
    Ok(())
}
fn digest(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|c| c.is_ascii_hexdigit())
}
fn validate(v: &mut V) -> Result<()> {
    if !shnir_protocol::build(v) {
        return Err(BAD);
    }
    only(
        v,
        &[
            "schema_version",
            "project_id",
            "build_id",
            "release",
            "platform",
            "package",
            "ci",
            "sources",
            "modules",
            "previous",
            "report_sha256",
            "dump_sha256",
            "channel",
            "plan_hash",
        ],
    )?;
    for key in ["report_sha256", "dump_sha256", "plan_hash"] {
        if !v[key].is_null() && !digest(v[key].as_str().ok_or(BAD)?, 64) {
            return Err(BAD);
        }
    }
    if !v["channel"].is_null() {
        req(v, "channel")?;
    }
    if !v["channel"].is_null() && v["package"].is_null() {
        return Err(BAD);
    }
    let release = v["release"].as_str().ok_or(BAD)?;
    if release.contains(['/', '\\', ':']) || shnir_core::scrub(release) != release {
        return Err(BAD);
    }
    if !v["package"].is_null() {
        only(&v["package"], &["name", "size", "sha256"])?
    }
    if !v["ci"].is_null() {
        only(
            &v["ci"],
            &["provider", "instance", "project", "run_id", "attempt_id"],
        )?
    }
    for k in ["sources", "modules"] {
        if v[k].is_null() {
            v[k] = json!([])
        }
    }
    for s in v["sources"].as_array().ok_or(BAD)? {
        match s["kind"].as_str() {
            Some("git") => {
                only(s, &["kind", "root", "commit"])?;
                let c = s["commit"].as_str().ok_or(BAD)?;
                if !digest(c, 40) && !digest(c, 64) {
                    return Err(BAD);
                }
            }
            Some("lode") => {
                only(
                    s,
                    &[
                        "kind",
                        "root",
                        "instance",
                        "depot",
                        "revision",
                        "branch",
                        "port",
                        "shelf_id",
                        "shelf_version",
                    ],
                )?;
                if let Some(branch) = s.get("branch") {
                    let b = branch.as_str().ok_or(BAD)?;
                    if b.len() > 128 || !b.split('/').all(id) {
                        return Err(BAD);
                    }
                }
                if let Some(port) = s.get("port")
                    && !port.as_u64().is_some_and(|x| (1..=65535).contains(&x))
                {
                    return Err(BAD);
                }
                if s.get("shelf_id").is_some() != s.get("shelf_version").is_some() {
                    return Err(BAD);
                }
                for k in ["shelf_id", "shelf_version"] {
                    if s.get(k).is_some() && s[k].as_u64().unwrap_or_default() == 0 {
                        return Err(BAD);
                    }
                }
                req(s, "instance")?;
                req(s, "depot")?;
                s["revision"].as_u64().ok_or(BAD)?;
            }
            _ => return Err(BAD),
        }
    }
    let package = v["package"].clone();
    for m in v["modules"].as_array_mut().ok_or(BAD)? {
        only(m, &["name", "pdb_guid", "pdb_age", "sha256"])?;
        let guid = m["pdb_guid"]
            .as_str()
            .ok_or(BAD)?
            .replace('-', "")
            .to_ascii_uppercase();
        let age = m["pdb_age"]
            .as_u64()
            .filter(|n| *n <= u32::MAX as u64)
            .ok_or(BAD)?;
        if !digest(&guid, 32) {
            return Err(BAD);
        }
        m["pdb_guid"] = json!(guid);
        m["debug_id"] = json!(format!("{guid}-{age}"));
        if m["name"] == package["name"] {
            if !m["sha256"].is_null() && m["sha256"] != package["sha256"] {
                return Err(BAD);
            }
            m["sha256"] = package["sha256"].clone();
        }
        if !m["sha256"].is_null() && !digest(m["sha256"].as_str().ok_or(BAD)?, 64) {
            return Err(BAD);
        }
    }
    Ok(())
}

impl App {
    pub async fn register(&self, a: &Actor, p: &str, mut v: V) -> Result<V> {
        self.check(a, p, "publish").await?;
        validate(&mut v)?;
        let encoded = v.to_string();
        let b = req(&v, "build_id")?;
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let existing: Option<String> =
            scalar("SELECT manifest FROM builds WHERE project=? AND id=?")
                .bind(p)
                .bind(b)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(old) = existing {
            if old != encoded {
                return Err(Fault(409, "idempotency_conflict"));
            }
            return Ok(json!({"build_id":b,"created":false}));
        }
        if !v["previous"].is_null() {
            let prev = req(&v, "previous")?;
            scalar::<_, String>("SELECT id FROM builds WHERE project=? AND id=?")
                .bind(p)
                .bind(prev)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(BAD)?;
        }
        q("INSERT INTO builds VALUES(?,?,?)")
            .bind(p)
            .bind(b)
            .bind(encoded)
            .execute(&mut *tx)
            .await?;
        q("INSERT INTO releases VALUES(?,?,?)")
            .bind(p)
            .bind(b)
            .bind(v["previous"].as_str())
            .execute(&mut *tx)
            .await?;
        for m in v["modules"].as_array().ok_or(BAD)? {
            let d = req(m, "debug_id")?;
            if let Some(sha) = m["sha256"].as_str() {
                let conflict:bool=scalar("SELECT EXISTS(SELECT 1 FROM build_modules WHERE project=? AND debug_id=? AND image_sha!=? UNION ALL SELECT 1 FROM symbols WHERE project=? AND debug_id=? AND kind='image' AND sha!=?)").bind(p).bind(d).bind(sha).bind(p).bind(d).bind(sha).fetch_one(&mut *tx).await?;
                if conflict {
                    return Err(Fault(409, "image_conflict"));
                }
            }
            q("INSERT INTO build_modules VALUES(?,?,?,?,?)")
                .bind(p)
                .bind(b)
                .bind(d)
                .bind(req(m, "name")?)
                .bind(m["sha256"].as_str())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.audit(a, "register_build", p, b).await?;
        Ok(json!({"build_id":b,"created":true}))
    }
    pub async fn channel(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        self.check(a, p, "publish").await?;
        let b = req(v, "build_id")?;
        let channel = req(v, "channel")?;
        let seq:i64=scalar("INSERT INTO assignments(project,channel,build,at,actor) SELECT project,?,id,?,? FROM builds WHERE project=? AND id=? AND json_type(manifest,'$.package')='object' RETURNING seq").bind(channel).bind(now()).bind(&a.actor).bind(p).bind(b).fetch_optional(self.db()).await?.ok_or(MISSING)?;
        self.audit(a, "assign_channel", p, b).await?;
        Ok(json!({"seq":seq,"channel":channel,"build_id":b}))
    }
    pub async fn build_info(&self, p: &str, b: &str) -> Result<V> {
        let s: String = scalar("SELECT manifest FROM builds WHERE project=? AND id=?")
            .bind(p)
            .bind(b)
            .fetch_optional(self.db())
            .await?
            .ok_or(MISSING)?;
        let mut v: V = serde_json::from_str(&s).map_err(|_| BAD)?;
        let rows=q("SELECT m.debug_id,s.kind,s.sha FROM build_modules m JOIN symbols s USING(project,debug_id) WHERE m.project=? AND m.build=?").bind(p).bind(b).fetch_all(self.db()).await?;
        for m in v["modules"].as_array_mut().ok_or(BAD)? {
            for k in ["image", "pdb"] {
                m[k] = json!(
                    rows.iter()
                        .find(|r| r.get::<&str, _>("debug_id") == m["debug_id"]
                            && r.get::<&str, _>("kind") == k)
                        .map(|r| r.get::<&str, _>("sha"))
                );
            }
        }
        let rows=q("SELECT seq,channel,at FROM assignments WHERE project=? AND build=? ORDER BY seq DESC LIMIT 50").bind(p).bind(b).fetch_all(self.db()).await?;
        v["assignments"]=json!(rows.iter().map(|r|json!({"seq":r.get::<i64,_>("seq"),"channel":r.get::<&str,_>("channel"),"at":stamp(r.get("at"))})).collect::<Vec<_>>());
        v["has_lode"] = json!(
            v["sources"]
                .as_array()
                .ok_or(BAD)?
                .iter()
                .any(|s| s["kind"] == "lode")
        );
        if v["ci"]["provider"] == "smelter"
            && let Ok(host) = std::env::var("SHNIR_SMELTER_HOST")
            && !host.is_empty()
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c))
            && std::env::var("SHNIR_SMELTER_INSTANCE").ok().as_deref()
                == v["ci"]["instance"].as_str()
        {
            v["run_url"] = json!(format!(
                "https://{host}/api/v1/runs/{}/game",
                req(&v["ci"], "run_id")?
            ));
        }
        Ok(v)
    }
    pub async fn symbol(&self, a: &Actor, p: &str, b: &str, tmp: &Path, sha: &str) -> Result<V> {
        self.check(a, p, "publish").await?;
        let path = tmp.to_owned();
        let info = tokio::task::spawn_blocking(move || shnir_win::identity(&path))
            .await
            .map_err(|_| Fault(503, "worker_error"))?;
        if info["status"] == "unsupported_platform" {
            return Err(Fault(422, "unsupported_platform"));
        }
        if info["status"] != "matched" {
            return Err(Fault(422, "invalid_symbol"));
        }
        let d = req(&info, "debug_id")?;
        let k = req(&info, "kind")?;
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let mismatch = Fault(422, "symbols_mismatch");
        let r = q("SELECT image_sha FROM build_modules WHERE project=? AND build=? AND debug_id=?")
            .bind(p)
            .bind(b)
            .bind(d)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(mismatch.clone())?;
        if k == "image"
            && r.get::<Option<&str>, _>("image_sha")
                .is_some_and(|s| s != sha)
        {
            return Err(mismatch);
        }
        let old: Option<String> =
            scalar("SELECT sha FROM symbols WHERE project=? AND debug_id=? AND kind=?")
                .bind(p)
                .bind(d)
                .bind(k)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(old) = old {
            if old != sha {
                return Err(Fault(409, "symbol_conflict"));
            }
            return Ok(json!({"created":false,"debug_id":d,"kind":k,"sha256":sha}));
        }
        let n = fs::metadata(tmp).await?.len() as i64;
        let used: i64 = scalar("SELECT coalesce(sum(size),0) FROM symbols WHERE project=?")
            .bind(p)
            .fetch_one(&mut *tx)
            .await?;
        if used + n > self.quota {
            return Err(Fault(507, "project_quota"));
        }
        let name = uid();
        let dest = self.store.root.join("symbols").join(&name);
        q("INSERT INTO symbols VALUES(?,?,?,?,?,?)")
            .bind(p)
            .bind(d)
            .bind(k)
            .bind(sha)
            .bind(n)
            .bind(name)
            .execute(&mut *tx)
            .await?;
        let count=q("INSERT INTO jobs(project,id) SELECT e.project,e.id FROM events e JOIN build_modules m ON m.project=e.project AND m.build=json_extract(e.payload,'$.build_id') JOIN files f ON f.project=e.project AND f.id=e.id WHERE json_valid(e.payload) AND m.project=? AND m.debug_id=? AND f.kind='minidump' AND f.state='available' ON CONFLICT(project,id) DO UPDATE SET lease=NULL,until=0,tries=0").bind(p).bind(d).execute(&mut *tx).await?.rows_affected();
        fs::rename(tmp, &dest).await?;
        if let Err(e) = tx.commit().await {
            let _ = fs::remove_file(dest).await;
            return Err(e.into());
        }
        self.audit(a, "publish_symbols", p, d).await?;
        Ok(json!({"created":true,"debug_id":d,"kind":k,"sha256":sha,"queued":count}))
    }
}
