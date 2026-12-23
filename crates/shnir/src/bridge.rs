//! Explicit local operations only. Never invoke client programs from server requests.
use super::*;
use shnir_protocol::id;
use std::process::Command;

fn run(mut cmd: Command) -> Result<Vec<u8>> {
    cmd.env_remove("SHNIR_TOKEN_FILE")
        .env_remove("SHNIR_DATA")
        .env_remove("SHNIR_URL");
    let result = cmd.output()?;
    ensure!(
        result.status.success() && result.stdout.len() <= 8 << 20,
        "local client unavailable"
    );
    Ok(result.stdout)
}
fn diff(root: &str, cfg: &V, old: &V, new: &V) -> Result<Vec<V>> {
    let module = cfg["module"].as_str().unwrap_or("");
    ensure!(module.is_empty() || id(module), "module");
    let item =
        |status: &str, path: &str| json!({"root":root,"status":status,"path":path,"module":module});
    if ["kind", "instance", "port", "depot", "branch"]
        .iter()
        .any(|k| old[*k] != new[*k])
    {
        return Ok(vec![item("unrelated", "")]);
    }
    let mut paths = std::collections::BTreeMap::new();
    if new["kind"] == "git" {
        let repo =
            Path::new(cfg["repository"].as_str().context("missing local repo")?).canonicalize()?;
        let git = |args: &[&str]| {
            let mut c = Command::new("git");
            c.current_dir(&repo)
                .args(args)
                .env("GIT_OPTIONAL_LOCKS", "0")
                .env("GIT_NO_LAZY_FETCH", "1")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE");
            run(c)
        };
        let sha = |v: &V| {
            v["commit"]
                .as_str()
                .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned)
                .context("commit")
        };
        let (a, b) = (sha(old)?, sha(new)?);
        git(&["cat-file", "-e", &format!("{a}^{{commit}}")])?;
        git(&["cat-file", "-e", &format!("{b}^{{commit}}")])?;
        if git(&["merge-base", "--is-ancestor", &a, &b]).is_err() {
            return Ok(vec![item("unrelated", "")]);
        }
        let result = String::from_utf8(git(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--numstat",
            "-z",
            &a,
            &b,
            "--",
        ])?)?;
        for line in result.split_terminator('\0') {
            let mut parts = line.splitn(3, '\t');
            let bin = parts.next() == Some("-");
            parts.next();
            paths.insert(parts.next().context("path")?.to_owned(), bin);
        }
    } else {
        let (origin, depot, branch) = lode_root(cfg, new)?;
        ensure!(
            old["shelf_id"].is_null() && new["shelf_id"].is_null(),
            "shelf diff unavailable"
        );
        let (base, target) = (
            old["revision"].as_u64().context("revision")?,
            new["revision"].as_u64().context("revision")?,
        );
        let mut c = Command::new("lode");
        c.args([
            "--json",
            "--server",
            origin.as_str().trim_end_matches('/'),
            "log",
            "--depot",
            depot,
            "-b",
            branch,
            "-v",
            "-n",
            "101",
            "--before",
            &target.checked_add(1).context("revision")?.to_string(),
        ]);
        let logs = shnir_protocol::parse(&run(c)?)?;
        let mut expected = target;
        let mut found = false;
        for revision in logs["revisions"].as_array().context("history")? {
            if revision["rev"] != expected {
                continue;
            }
            if expected == base {
                found = true;
                break;
            }
            for f in revision["changes"].as_array().context("changes")? {
                let path = f["path"].as_str().context("path")?;
                let binary = matches!(
                    path.rsplit('.')
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "uasset" | "umap" | "exe" | "png" | "dll" | "bin" | "pak" | "jpg" | "fbx"
                );
                paths.insert(path.to_owned(), binary);
            }
            expected = revision["parent"].as_u64().unwrap_or(0);
        }
        if !found {
            return Ok(vec![item(
                if logs["more"] == true {
                    "truncated"
                } else {
                    "unrelated"
                },
                "",
            )]);
        }
    }
    if paths.is_empty() {
        return Ok(vec![item("unchanged", "")]);
    }
    let mut out = vec![];
    for (path, binary) in paths {
        ensure!(
            path.len() <= 256 && path.split('/').all(|c| id(c) && !c.starts_with('-')),
            "unsafe path"
        );
        if out.len() == 120 {
            out.push(item("truncated", ""));
            break;
        }
        out.push(item(if binary { "binary" } else { "changed" }, &path))
    }
    Ok(out)
}
pub async fn changes(
    r: &Remote,
    p: &str,
    base: &str,
    build: &str,
    config: &Path,
    publish: bool,
) -> Result<V> {
    let cfg = read(config)?;
    ensure!(
        id(p)
            && id(build)
            && id(base)
            && cfg["project_id"] == p
            && cfg["origin"] == r.url.trim_end_matches("/api/v1"),
        "mapping mismatch"
    );
    let fetch = |b: &str| {
        r.call(
            "get_build".into(),
            json!({"project_id":p,"build_id":b}),
            false,
        )
    };
    let (left, right) = (fetch(base).await?, fetch(build).await?);
    let mut items = vec![];
    for source in right["sources"].as_array().context("build unavailable")? {
        let root = source["root"].as_str().context("root")?;
        let prior = left["sources"]
            .as_array()
            .context("base unavailable")?
            .iter()
            .find(|s| s["root"] == root);
        if let Some(old) = prior {
            let cfg = &cfg["roots"][root];
            items.extend(
                diff(root, cfg, old, source)
                    .unwrap_or_else(|_| vec![json!({"root":root,"status":"unavailable"})]),
            );
        }
    }
    let payload = json!({"project_id":p,"base_build_id":base,"build_id":build,"items":items});
    if !publish {
        return Ok(payload);
    }
    Ok(r.request(Method::POST, &format!("/projects/{p}/changes"))
        .json(&payload)
        .send()
        .await?
        .json()
        .await?)
}

#[derive(clap::Args)]
pub struct BeadsOptions {
    #[arg(value_parser=["preview","link","create"])]
    action: String,
    project: String,
    issue: String,
    #[arg(long)]
    workspace: PathBuf,
    #[arg(long)]
    instance: String,
    #[arg(long)]
    task: Option<String>,
    #[arg(long)]
    approve: Option<String>,
}
pub async fn beads(r: &Remote, b: BeadsOptions) -> Result<V> {
    let (p, i) = (&b.project, &b.issue);
    ensure!(
        [p, i, &b.instance].iter().all(|s| id(s)),
        "invalid identifier"
    );
    let dir = b.workspace.canonicalize()?;
    let external = format!("shnir/{}/{p}/{i}", b.instance);
    let title = format!("Investigate Shnir {p} issue {i}");
    let identity: V = r
        .request(Method::GET, "/access")
        .send()
        .await?
        .json()
        .await?;
    ensure!(
        matches!(identity["role"].as_str(), Some("operator" | "admin")),
        "operator required"
    );
    let issue = r
        .call(
            "get_issue".into(),
            json!({"project_id":p,"issue_id":i}),
            false,
        )
        .await?;
    ensure!(issue["issue_id"] == *i, "issue unavailable");
    let mut plan = json!({"title":title,"external_ref":external,"workspace":dir,"revision":issue["revision"],"task":b.task,"server":r.url});
    let digest = shnir_store::hash(plan.to_string());
    plan["plan_id"] = json!(digest);
    if b.action == "preview" {
        return Ok(plan);
    }
    ensure!(
        b.approve.as_deref() == Some(&digest),
        "review preview first"
    );
    let bd = |args: &[&str]| -> Result<V> {
        let mut c = Command::new("bd");
        c.current_dir(&dir).args(args).arg("--json");
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().to_uppercase().starts_with("BEADS_") {
                c.env_remove(name);
            }
        }
        shnir_protocol::parse(&run(c)?)
    };
    let path = dir.join(".beads");
    ensure!(
        path.symlink_metadata()?.is_dir()
            && Path::new(bd(&["where"])?["path"].as_str().context("bd workspace")?)
                .canonicalize()?
                == path.canonicalize()?,
        "workspace mismatch"
    );
    let lock = fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(path.join("shnir.gate.lock"))?;
    lock.lock()?;
    let matches = bd(&["list", "--all", "--limit", "0", "--external-ref", &external])?;
    let found = matches.as_array().context("bd list")?;
    ensure!(found.len() <= 1, "ambiguous external reference");
    let task = if let Some(row) = found.first() {
        let task = row["id"].as_str().context("task")?;
        ensure!(
            b.task.as_deref().is_none_or(|t| t == task),
            "different task linked"
        );
        task.to_owned()
    } else if b.action == "link" {
        let t = b
            .task
            .as_deref()
            .filter(|t| id(t) && !t.starts_with('-'))
            .context("task")?;
        let prior = bd(&["show", t])?;
        ensure!(
            prior[0]["id"] == t && prior[0]["external_ref"].as_str().unwrap_or("").is_empty(),
            "task already linked"
        );
        bd(&["update", t, "--external-ref", &external])?;
        t.to_owned()
    } else {
        ensure!(b.task.is_none(), "unexpected task");
        bd(&["create", &title, "--external-ref", &external, "-t", "bug"])?["id"]
            .as_str()
            .context("created task")?
            .to_owned()
    };
    ensure!(
        id(&task) && !task.starts_with('-') && bd(&["show", &task])?[0]["external_ref"] == external,
        "external reference mismatch"
    );
    Ok(r.request(Method::POST, &format!("/projects/{p}/links"))
        .json(&json!({"issue_id":i,"instance":b.instance,"task":task}))
        .send()
        .await?
        .json()
        .await?)
}

fn lode_root<'a>(cfg: &V, new: &'a V) -> Result<(url::Url, &'a str, &'a str)> {
    let origin = url::Url::parse(cfg["origin"].as_str().context("origin")?)?;
    ensure!(
        origin.host_str() == new["instance"].as_str()
            && origin.port().map(u64::from) == new["port"].as_u64()
            && origin.path() == "/"
            && origin.username().is_empty()
            && origin.password().is_none()
            && origin.query().is_none()
            && origin.fragment().is_none()
            && (origin.scheme() == "https"
                || origin.scheme() == "http" && origin.host_str() == Some("127.0.0.1")),
        "Lode mapping"
    );
    ensure!(new["shelf_id"].is_null(), "shelf source unavailable");
    let depot = new["depot"]
        .as_str()
        .filter(|s| id(s) && !s.starts_with('-'))
        .context("depot")?;
    let branch = new["branch"]
        .as_str()
        .filter(|b| !b.starts_with('-') && b.split('/').all(id))
        .context("branch")?;
    Ok((origin, depot, branch))
}
#[derive(clap::Args)]
pub struct SourceOptions {
    project: String,
    event: String,
    frame: usize,
    #[arg(long)]
    config: PathBuf,
    #[arg(long)]
    root: String,
    #[arg(long)]
    file: String,
}

// The operator supplies the relative path. A frame and an immutable manifest constrain
// the lookup, but neither an event nor MCP can select a local repo or a server.
pub async fn source(r: &Remote, o: SourceOptions) -> Result<V> {
    let cfg = read(&o.config)?;
    ensure!(
        id(&o.project)
            && id(&o.event)
            && id(&o.root)
            && cfg["project_id"] == o.project
            && cfg["origin"] == r.url.trim_end_matches("/api/v1"),
        "mapping mismatch"
    );
    ensure!(
        o.file.len() <= 256 && o.file.split('/').all(|c| id(c) && !c.starts_with('-')),
        "unsafe path"
    );
    let e = r
        .call(
            "get_event".into(),
            json!({"project_id":o.project,"event_id":o.event}),
            false,
        )
        .await?;
    let frame = &e["exception"]["frames"][o.frame];
    let row = frame["line"]
        .as_u64()
        .filter(|n| (1..=8_388_608).contains(n))
        .context("missing line")? as usize;
    let mapping = &cfg["roots"][&o.root];
    ensure!(
        frame["project"] != false
            && frame["module"].is_string()
            && mapping["module"] == frame["module"]
            && frame["file"].as_str() == o.file.rsplit('/').next(),
        "frame mismatch"
    );
    let mut roots = e["build"]["sources"]
        .as_array()
        .context("missing manifest")?
        .iter()
        .filter(|s| s["root"] == o.root);
    let src = roots.next().context("missing root")?;
    ensure!(roots.next().is_none(), "ambiguous root");
    let bytes = match src["kind"].as_str() {
        Some("git") => {
            let sha = src["commit"]
                .as_str()
                .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit()))
                .context("commit")?;
            let dir =
                Path::new(mapping["repository"].as_str().context("repository")?).canonicalize()?;
            let mut cmd = Command::new("git");
            cmd.current_dir(dir)
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env("GIT_NO_LAZY_FETCH", "1")
                .env("GIT_NO_REPLACE_OBJECTS", "1")
                .args(["cat-file", "blob", &format!("{sha}:{}", o.file)]);
            run(cmd)?
        }
        Some("lode") => {
            let (origin, depot, branch) = lode_root(mapping, src)?;
            let rev = src["revision"].as_u64().context("revision")?;
            let mut cmd = Command::new("lode");
            cmd.args([
                "--server",
                origin.as_str().trim_end_matches('/'),
                "cat",
                "--depot",
                depot,
                "-b",
                branch,
                "--",
                &format!("{}@r{rev}", o.file),
            ]);
            run(cmd)?
        }
        _ => anyhow::bail!("unsupported source"),
    };
    let text = std::str::from_utf8(&bytes)?;
    ensure!(!text.contains('\0'), "binary file");
    let line = text
        .lines()
        .nth(row - 1)
        .filter(|s| s.len() <= 4096)
        .context("line unavailable")?;
    Ok(
        json!({"schema_version":1,"event_id":o.event,"build_id":e["build_id"],"source":src,
        "frame":o.frame,"path":o.file,"line":row,"text":line}),
    )
}

// Select a single incident and cycle locally. qa.get can include comments,
// usernames, device identifiers, older verdicts and unrelated incidents.
pub fn qa_export(export: &V, instance: &str, project: &str, issue: &str) -> Result<V> {
    let qa = export.get("data").unwrap_or(export);
    fn pick(v: &V, keys: &[&str]) -> V {
        V::Object(
            keys.iter()
                .filter_map(|k| v.get(*k).map(|value| ((*k).into(), value.clone())))
                .collect(),
        )
    }
    fn candidate(v: &V) -> V {
        let mut c = pick(
            v,
            &[
                "id",
                "origin",
                "quality",
                "instance",
                "project",
                "run_id",
                "attempt_id",
                "platform",
            ],
        );
        c["package"] = pick(&v["package"], &["name", "size", "sha256"]);
        c["sources"] = V::Array(
            v["sources"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| {
                    pick(
                        s,
                        &[
                            "kind", "instance", "oid", "depot", "branch", "revision", "shelf_id",
                        ],
                    )
                })
                .collect(),
        );
        c
    }
    fn checks(v: &V) -> V {
        V::Array(
            v["checks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| {
                    let mut item = pick(c, &["kind", "profile", "result", "graphics_api"]);
                    if c["device"].as_str().is_some_and(shnir_protocol::gpu_device) {
                        item["device"] = json!("recorded")
                    }
                    item
                })
                .collect(),
        )
    }
    let mut out = pick(
        qa,
        &["task_id", "revision", "profile", "cycle_id", "candidate_id"],
    );
    out["incidents"] = V::Array(
        qa["incidents"]
            .as_array()
            .context("missing incidents")?
            .iter()
            .filter(|r| {
                r["instance"] == instance && r["project"] == project && r["issue_id"] == issue
            })
            .map(|r| {
                pick(
                    r,
                    &["instance", "project", "issue_id", "task_id", "task_key"],
                )
            })
            .collect(),
    );
    out["candidate"] = candidate(&qa["candidate"]);
    out["checks"] = checks(qa);
    out["verdicts"] = V::Array(
        qa["verdicts"]
            .as_array()
            .context("missing verdicts")?
            .iter()
            .filter(|v| v["cycle_id"] == qa["cycle_id"])
            .map(|v| {
                let mut item = pick(v, &["id", "cycle_id", "candidate_id", "result"]);
                item["candidate"] = candidate(&v["candidate"]);
                item["checks"] = checks(v);
                item
            })
            .collect(),
    );
    Ok(out)
}
