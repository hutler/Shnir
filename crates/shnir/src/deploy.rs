//! Single-host installation, bound to an explicit plan and an owner-controlled directory.
use super::*;
use shnir_store::{hash, now};
use std::process::{Command, Stdio};
#[derive(Clone, Copy, clap::ValueEnum, PartialEq)]
pub enum Mode {
    Plan,
    Apply,
    Check,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    schema_version: u32,
    listen: SocketAddr,
    project: String,
    owner: String,
}
fn failure(code: &str, next: &str) -> V {
    json!({"schema_version":1,"ok":false,"error":{"code":code,"next":next}})
}
pub(super) fn validated(bytes: &[u8]) -> Result<()> {
    let c: Config = serde_json::from_slice(bytes)?;
    ensure!(
        c.schema_version == 1
            && c.listen.ip() == std::net::Ipv4Addr::LOCALHOST
            && c.listen.port() != 0
            && shnir_protocol::id(&c.project)
            && shnir_protocol::id(&c.owner),
        "invalid_config"
    );
    Ok(())
}
pub(super) async fn offline(root: &Path) -> Result<()> {
    let path = root
        .parent()
        .context("missing_parent")?
        .join("settings.json");
    let bytes = fs::read(&path)?;
    validated(&bytes)?;
    stage(root, &serde_json::from_slice(&bytes)?, &hash(&bytes)).await?;
    secret_file(&root.join("deploy.json"), &bytes)?;
    fs::remove_file(path)?;
    Ok(())
}
async fn stage(path: &Path, cfg: &Config, fingerprint: &str) -> Result<()> {
    init(path).await?;
    let store = Store::open(path).await?;
    let app = App {
        store: Arc::new(store),
        uploads: Arc::new(tokio::sync::Semaphore::new(1)),
        quota: 0,
        max_events: 0,
    };
    let actor = app
        .auth(
            &fs::read_to_string(path.join("admin.token"))?,
            false,
            "deploy",
        )
        .await
        .map_err(|_| anyhow::anyhow!("bootstrap"))?;
    let p = &cfg.project;
    sqlx::query("INSERT INTO projects(id,name) VALUES(?,?)")
        .bind(p)
        .bind(p)
        .execute(app.db())
        .await?;
    app.audit(&actor, "create", p, p)
        .await
        .map_err(|_| anyhow::anyhow!("audit"))?;
    for role in ["agent", "ingest"] {
        let v = app
            .issue_key(
                &actor,
                p,
                &json!({"actor_id":role,"role":role,"owner":cfg.owner}),
            )
            .await
            .map_err(|_| anyhow::anyhow!("issue"))?;
        secret_file(
            &path.join(format!("{role}.token")),
            v["token"].as_str().context("missing token")?.as_bytes(),
        )?;
    }
    app.db().close().await;
    drop(app);
    secret_file(&path.join("deployment"), fingerprint.as_bytes())?;
    Ok(())
}
fn spawn(root: &Path, listen: SocketAddr) -> Result<std::process::Child> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("--data-dir")
        .arg(root)
        .args(["serve", "--listen", &listen.to_string()])
        .env_remove("SHNIR_TOKEN_FILE")
        .env_remove("SHNIR_URL")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        shnir_win::private_stdio();
        cmd.creation_flags(0x08000200);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    Ok(cmd.spawn()?)
}
async fn probe(cli: &Cli, cfg: &Config) -> V {
    let v = doctor::check(cli, None, true, None).await;
    if v["ok"] == true
        && (v["identity"]["project_id"] != cfg.project
            || v["identity"]["role"] != "agent"
            || v["identity"]["actor_id"] != "agent"
            || v["api_version"] != 1
            || v["server_version"] != env!("CARGO_PKG_VERSION"))
    {
        return failure("deployment_mismatch", "verify_version_and_identity");
    }
    v
}
pub async fn run(path: &Path, mode: Mode, config: &Path, approve: Option<&str>) -> V {
    match execute(path, mode, config, approve).await {
        Ok(v) => v,
        Err(_) => failure("deployment_io", "check_directory_permissions_and_space"),
    }
}
async fn execute(path: &Path, mode: Mode, config: &Path, approve: Option<&str>) -> Result<V> {
    let bytes = fs::read(config)?;
    let Ok(cfg) = serde_json::from_slice::<Config>(&bytes) else {
        return Ok(failure("invalid_config", "validate_deploy_config"));
    };
    if cfg.schema_version != 1
        || !matches!(cfg.listen.ip(),std::net::IpAddr::V4(ip) if ip==std::net::Ipv4Addr::LOCALHOST)
        || cfg.listen.port() == 0
        || !shnir_protocol::id(&cfg.project)
        || !shnir_protocol::id(&cfg.owner)
    {
        return Ok(failure("invalid_config", "use_loopback_and_valid_ids"));
    }
    let abs = std::path::absolute(path)?;
    let dir = abs.parent().context("parent")?.canonicalize()?;
    let name = abs.file_name().context("name")?;
    let root = dir.join(name);
    let fingerprint = hash(&bytes);
    let url = format!("https://{}", cfg.listen);
    let cli = Cli {
        data_dir: root.clone(),
        server: url.clone(),
        token_file: Some(root.join("agent.token")),
        ca: None,
        json: true,
        cmd: super::Command::Whoami,
    };
    let exists = match root.symlink_metadata() {
        Ok(m) if !m.is_dir() => return Ok(failure("invalid_data_dir", "use_private_directory")),
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.into()),
    };
    if !shnir_store::has_space(&dir, 0).unwrap_or(false) {
        return Ok(failure("storage_full", "check_disk_space"));
    }
    let mut cert = String::new();
    if exists {
        let local = doctor::check(&cli, None, false, None).await;
        if local["ok"] != true {
            return Ok(local);
        }
        if !["deployment", "ingest.token", "agent.token"]
            .iter()
            .all(|file| {
                root.join(file)
                    .symlink_metadata()
                    .is_ok_and(|m| m.is_file() && m.len() > 0)
            })
            || fs::read_to_string(root.join("deployment")).ok().as_deref() != Some(&fingerprint)
        {
            return Ok(failure(
                "installation_conflict",
                "verify_config_and_existing_installation",
            ));
        }
        cert = hash(fs::read(root.join("cert.pem"))?);
    }
    let available = std::net::TcpListener::bind(cfg.listen).is_ok();
    let mut check = V::Null;
    if !available {
        if !exists {
            return Ok(failure("listen_unavailable", "check_address_and_port"));
        }
        check = probe(&cli, &cfg).await;
        if check["ok"] != true {
            return Ok(check);
        }
    } else if mode == Mode::Check {
        return Ok(failure(
            if exists {
                "not_running"
            } else {
                "not_initialized"
            },
            "deploy_plan",
        ));
    }
    let actions = if !exists {
        vec![
            "init",
            "create_project",
            "issue_agent",
            "issue_ingest",
            "start",
            "check",
        ]
    } else if available {
        vec!["start", "check"]
    } else {
        vec![]
    };
    let mut plan = json!({"schema_version":1,"version":env!("CARGO_PKG_VERSION"),"server":url,"project":cfg.project,"owner":cfg.owner,"config_sha256":fingerprint,"data_dir":root,"certificate_sha256":cert,"actions":actions,"expires_at":(now()/900+1)*900});
    let plan_id = hash(plan.to_string());
    plan["plan_id"] = json!(plan_id);
    plan["ok"] = json!(true);
    plan["changed"] = json!(false);
    if !check.is_null() {
        plan["check"] = check;
    }
    if mode != Mode::Apply || actions.is_empty() {
        return Ok(plan);
    }
    if approve != Some(&plan_id) {
        return Ok(failure("approval_required", "review_new_plan"));
    }
    if !exists {
        let staging = dir.join(format!(".shnir-init-{}", uid()));
        if stage(&staging, &cfg, &fingerprint).await.is_err()
            || root.try_exists()?
            || fs::rename(&staging, &root).is_err()
        {
            // Never remove a directory on the basis of names from user configuration.
            return Ok(
                json!({"ok":false,"schema_version":1,"staging":staging,"error":{"code":"initialization_failed","next":"inspect_private_staging_and_replan"}}),
            );
        }
        plan["certificate_sha256"] = json!(hash(fs::read(root.join("cert.pem"))?));
    }
    let mut child = spawn(&root, cfg.listen)?;
    plan["changed"] = json!(true);
    plan["pid"] = json!(child.id());
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if child.try_wait()?.is_some() {
            break;
        }
        let ready = probe(&cli, &cfg).await;
        if ready["ok"] == true {
            plan["check"] = ready;
            return Ok(plan);
        }
        if ready["error"]["code"] != "unavailable" {
            plan["check"] = ready;
            break;
        }
    }
    plan["ok"] = json!(false);
    plan["error"] = json!({"code":"start_failed","next":"check_service_then_replan"});
    Ok(plan)
}
