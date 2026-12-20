//! Offline adapter. Only whitelisted facts are sent to Shnir. No Smelter credentials.
use super::*;
use chrono::DateTime;
use shnir_protocol::id;
use shnir_store::hash;
use std::io::Read;

fn local(root: &Path, name: &str, limit: u64) -> Result<PathBuf> {
    ensure!(id(name), "unsafe export name");
    let path = root.join(name);
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= limit && path.canonicalize()?.parent() == Some(root),
        "invalid export file"
    );
    Ok(path)
}
fn checksum(file: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut f = fs::File::open(file)?;
    let mut h = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}
pub async fn upload(r: &Remote, p: &str, b: &str, file: &Path) -> Result<V> {
    ensure!(id(p) && id(b), "invalid project or build");
    let digest = checksum(file)?;
    let f = tokio::fs::File::open(file).await?;
    Ok(
        r.request(Method::POST, &format!("/projects/{p}/builds/{b}/modules"))
            .timeout(Duration::from_secs(180))
            .header("x-content-sha256", digest)
            .header("content-length", f.metadata().await?.len())
            .body(f)
            .send()
            .await?
            .json()
            .await?,
    )
}
fn sources(plan: &V, commit: Option<String>) -> Result<Vec<V>> {
    let mut result = vec![];
    for s in plan["sources"]
        .as_array()
        .context("missing source snapshot")?
    {
        let root = s["path"]
            .as_str()
            .filter(|s| id(s))
            .context("invalid source alias")?;
        let revision = s["revision"].as_str().context("missing revision")?;
        match s["kind"].as_str() {
            Some("git") => result.push(json!({"root":root,"kind":"git","commit":revision})),
            Some("lode") => {
                let u = url::Url::parse(s["url"].as_str().context("missing Lode origin")?)?;
                ensure!(
                    (u.scheme() == "https"
                        || (u.scheme() == "http" && u.host_str() == Some("127.0.0.1")))
                        && u.username().is_empty()
                        && u.password().is_none()
                        && u.query().is_none()
                        && u.fragment().is_none(),
                    "invalid Lode origin"
                );
                // This is a snapshot only. Never fetch the URL from a plan.
                let mut src = json!({"root":root,"kind":"lode","revision":revision.parse::<u64>()?,"instance":u.host_str(),"depot":u.path().trim_matches('/')});
                if let Some(port) = u.port() {
                    src["port"] = json!(port)
                }
                if let Some(branch) = s["branch"].as_str() {
                    src["branch"] = json!(branch)
                }
                if !s["shelf"].is_null() {
                    src["shelf_id"] = json!(s["shelf"]["id"].as_u64().context("missing shelf id")?);
                    src["shelf_version"] = json!(
                        s["shelf"]["version"]
                            .as_u64()
                            .context("missing shelf version")?
                    );
                }
                result.push(src);
            }
            _ => bail!("unsupported source"),
        }
    }
    if let Some(c) = commit {
        ensure!(
            !result.iter().any(|s| s["kind"] == "git"),
            "cannot override plan revision"
        );
        result.push(json!({"root":"external","kind":"git","commit":c}))
    }
    Ok(result)
}
fn field<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|x| id(x))
        .context("missing or unsafe identifier")
}
pub async fn import(
    r: &Remote,
    p: &str,
    dir: &Path,
    instance: &str,
    ci_project: &str,
    commit: Option<String>,
    lode: &V,
) -> Result<V> {
    ensure!(
        id(instance) && id(p) && id(ci_project),
        "bad instance or project"
    );
    let root = dir.canonicalize()?;
    let json_file = |name: &str| read(&local(&root, name, 4 << 20)?);
    let report = json_file("report.json")?;
    let pipeline = json_file("plan.json")?;
    let artifacts = json_file("artifacts.json")?;
    let run = field(&report, "run_id")?;
    let attempt = field(&report, "attempt_id")?;
    let job = field(&report, "job_id")?;
    let matching = |x: &&V| x["attempt_id"] == attempt && x["run_id"] == run && x["job_id"] == job;
    let item = pipeline["runs"]
        .as_array()
        .context("missing runs")?
        .iter()
        .find(matching)
        .context("attempt mismatch")?;
    ensure!(
        pipeline["plan"]["version"] == 1
            && item["pipeline_id"] == pipeline["pipeline_id"]
            && item["status"] == "failed",
        "unverified attempt"
    );
    let rows = artifacts.as_array().context("missing artifacts")?;
    let verify = |path: &str, max: u64| -> Result<(PathBuf, String)> {
        let mut found = rows.iter().filter(|x| x["path"] == path);
        let row = found.next().context("artifact missing")?;
        ensure!(
            found.next().is_none() && matching(&row),
            "ambiguous artifact attempt"
        );
        let file = local(&root, path, max)?;
        let sha = checksum(&file)?;
        ensure!(
            row["sha256"] == sha && row["size"] == file.metadata()?.len(),
            "artifact hash or size mismatch"
        );
        Ok((file, sha))
    };
    let (log, report_sha) = verify("game.jsonl", 4 << 20)?;
    let lines = fs::read_to_string(log)?;
    let events = lines
        .lines()
        .map(|line| shnir_protocol::parse(line.as_bytes()))
        .collect::<Result<Vec<_>>>()?;
    let first = events.first().context("empty game.jsonl")?;
    let last = events.last().context("missing result")?;
    let result = field(&report["result"], "status")?;
    ensure!(
        first["event"] == "build"
            && first["version"] == 1
            && last["event"] == "result"
            && last["status"] == result
            && events.iter().filter(|e| e["event"] == "result").count() == 1,
        "invalid game report"
    );
    let crash = result == "crash";
    ensure!(
        crash || matches!(result, "timeout" | "failed"),
        "not a failure"
    );
    let package = field(first, "package")?;
    let (image, sha) = verify(package, 1u64 << 32)?;
    let size = image.metadata()?.len();
    let build = &report["build"];
    ensure!(
        build["package"] == package
            && build["sha256"] == sha
            && first["sha256"] == sha
            && build["size"] == size,
        "package mismatch"
    );
    let mut attachments = vec![];
    let mut dump = None;
    if !report["dump"].is_null() {
        ensure!(
            crash && report["dump"]["path"] == "crash.dmp",
            "unexpected dump"
        );
        let (path, sha) = verify("crash.dmp", 64 << 20)?;
        let mut signature = [0; 4];
        fs::File::open(&path)?.read_exact(&mut signature)?;
        let size = path.metadata()?.len();
        ensure!(
            &signature == b"MDMP"
                && report["dump"]["sha256"] == sha
                && report["dump"]["size"] == size,
            "dump mismatch"
        );
        attachments.push(json!({"kind":"minidump","file_id":"dump","sha256":sha,"size":size}));
        dump = Some(path);
    } else {
        ensure!(
            !rows.iter().any(|x| x["path"] == "crash.dmp"),
            "unverified dump"
        )
    }
    let mut modules = vec![];
    if package.to_ascii_lowercase().ends_with(".exe") {
        let i = shnir_win::identity(&image);
        if i["status"] != "unsupported_platform" {
            ensure!(
                i["status"] == "matched" && i["kind"] == "image",
                "no verified PE identity: {}",
                i["status"]
            );
            modules
                .push(json!({"name":package,"pdb_guid":i["guid"],"pdb_age":i["age"],"sha256":sha}));
        }
    }
    let bid = hash(json!([instance, ci_project, run, attempt, "game.jsonl", 0]).to_string());
    let eid = format!("sm-{bid}");
    let date =
        DateTime::from_timestamp_millis(item["created_at"].as_i64().context("missing timestamp")?)
            .context("invalid timestamp")?
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut manifest = json!({"schema_version":1,"build_id":bid,"platform":if package.ends_with(".exe"){"windows-x64"}else{"unknown"},"release":build["engine"].as_str().unwrap_or("unknown"),"ci":{"provider":"smelter","instance":instance,"project":ci_project,"run_id":run,"attempt_id":attempt},"package":{"name":package,"size":size,"sha256":sha},"modules":modules,"sources":sources(&pipeline["plan"],commit)?,"report_sha256":report_sha,"plan_hash":pipeline["plan"]["config_hash"]});
    // Optional historical channel assignment exported by the trusted publisher.
    if !lode.is_null() {
        if pipeline["plan"]["sources"]
            .as_array()
            .is_none_or(|sources| {
                let mut lode = sources.iter().filter(|s| s["kind"] == "lode").peekable();
                lode.peek().is_none()
                    || lode.any(|s| {
                        !s["url"]
                            .as_str()
                            .is_some_and(|url| url.starts_with("https://"))
                    })
            })
        {
            return Ok(json!({"error":{"code":"lode_source_mismatch"}}));
        }
        let origin = url::Url::parse(lode["origin"].as_str().context("missing Lode origin")?)?;
        for source in manifest["sources"]
            .as_array()
            .context("sources")?
            .iter()
            .filter(|s| s["kind"] == "lode")
        {
            if source["instance"].as_str() != origin.host_str()
                || source["port"].as_u64() != origin.port().map(u64::from)
                || source["depot"] != lode["depot"]
                || source["branch"] != lode["branch"]
            {
                return Ok(json!({"error":{"code":"lode_source_mismatch"}}));
            }
        }
    }
    if root.join("channel.json").try_exists()? {
        let channel = json_file("channel.json")?;
        ensure!(
            channel["run_id"] == run
                && channel["attempt_id"] == attempt
                && channel["sha256"] == sha,
            "channel package mismatch"
        );
        manifest["channel"] = json!(field(&channel, "channel")?);
    }
    if let Some(d) = attachments.first() {
        manifest["dump_sha256"] = d["sha256"].clone()
    }
    let mut event = json!({"schema_version":1,"event_id":eid,"kind":if crash{"crash"}else{"diagnostic"},"severity":if crash{"fatal"}else{"error"},"environment":"ci","occurred_at":date,"build_id":bid,"attachments":attachments,"message":format!("Smelter {result}"),"tags":{"report_sha256":report_sha,"result":result}});
    if let Some(scene) = events
        .iter()
        .find(|e| e["event"] == "scene")
        .and_then(|e| e["scene"].as_str())
        .filter(|s| id(s))
    {
        event["tags"]["scene"] = json!(scene)
    }
    if let Some(channel) = manifest.get("channel") {
        event["channel"] = channel.clone();
    }
    if crash {
        event["exception"] = json!({"type":"NativeCrash","module":package})
    }
    let post = |path: &str| r.request(Method::POST, &format!("/projects/{p}/{path}"));
    let registered: V = post("builds").json(&manifest).send().await?.json().await?;
    if registered.get("error").is_some() {
        return Ok(registered);
    }
    if !modules.is_empty() {
        let res = upload(r, p, &bid, &image).await?;
        if res.get("error").is_some() {
            return Ok(res);
        }
    }
    let mut receipt: V = post("imports/smelter")
        .json(&event)
        .send()
        .await?
        .json()
        .await?;
    if receipt.get("error").is_some() {
        return Ok(receipt);
    }
    if let Some(file) = dump
        && receipt["pending_files"]
            .as_array()
            .is_some_and(|s| !s.is_empty())
    {
        let f = tokio::fs::File::open(file).await?;
        let ack: V = r
            .request(
                Method::PUT,
                &format!("/projects/{p}/events/{eid}/attachments/dump"),
            )
            .header("content-length", f.metadata().await?.len())
            .body(f)
            .send()
            .await?
            .json()
            .await?;
        if ack.get("error").is_some() {
            return Ok(ack);
        }
        receipt["pending_files"] = json!([]);
        receipt["state"] = json!("queued");
    }
    receipt["build_id"] = json!(bid);
    Ok(receipt)
}

#[test]
fn pinned_sources_only() {
    let plan = json!({"sources":[{"kind":"lode","path":"assets","url":"https://lode.example/game","revision":"45"},{"kind":"git","path":"code","revision":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}]});
    let s = sources(&plan, None).unwrap();
    assert_eq!(s[0]["revision"], 45);
    assert_eq!(s[0]["depot"], "game");
    assert!(sources(&plan, Some("override".into())).is_err());
}
