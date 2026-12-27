#![forbid(unsafe_code)]
mod backup;
mod bridge;
mod deploy;
mod doctor;
mod http;
mod psina;
mod setup;
mod smelter;
mod unreal;
use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use reqwest::{Client, Method};
use serde_json::{Value as V, json};
use shnir_ops::App;
use shnir_store::{Store, secret_file, uid};
use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Parser)]
#[command(version, about = "Shnir diagnostics • HTTPS, CLI, MCP")]
struct Cli {
    #[arg(long, default_value = ".shnir", env = "SHNIR_DATA")]
    data_dir: PathBuf,
    #[arg(long, default_value = "https://127.0.0.1:7444", env = "SHNIR_URL")]
    server: String,
    #[arg(long, env = "SHNIR_TOKEN_FILE")]
    token_file: Option<PathBuf>,
    #[arg(long)]
    ca: Option<PathBuf>,
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Command,
}
#[derive(Subcommand)]
enum Command {
    Init,
    /// Verify a signed offline package or plan a rollback. Applying requires the returned plan hash.
    Setup(setup::Options),
    /// Validate and migrate a private candidate data copy while stopped.
    #[command(hide = true)]
    PrepareCandidate,
    #[command(hide = true)]
    StageDeploy,
    /// Create a private SQLite snapshot with all referenced symbols and attachments.
    Backup {
        directory: PathBuf,
    },
    /// Verify the snapshot and print the manifest SHA-256 for review.
    VerifyBackup {
        directory: PathBuf,
    },
    /// Restore into a new data directory, with fresh TLS identity and administrator.
    Restore {
        directory: PathBuf,
        #[arg(long)]
        approve: String,
    },
    Deploy {
        #[arg(value_enum)]
        mode: deploy::Mode,
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        approve: Option<String>,
    },
    /// Authenticated ingestion test, no stored event.
    Probe {
        project: String,
    },
    Serve {
        /// Only for a trusted PSina supervisor with private inherited pipes.
        #[arg(long)]
        psina_stdio: bool,
        #[arg(long, default_value = "127.0.0.1:7444")]
        listen: SocketAddr,
        #[arg(long, default_value_t = 1_000_000)]
        max_events: i64,
        #[arg(long, default_value_t = 10240)]
        quota_mib: i64,
        /// Opt in a project to the public Unreal DataRouter endpoint. Repeat for each project.
        #[arg(long)]
        ue_project: Vec<String>,
        /// Enable Streamable HTTP MCP for one or more exact HTTPS origins.
        #[arg(long)]
        mcp_origin: Vec<String>,
    },
    Builds {
        #[command(subcommand)]
        action: Builds,
    },
    Symbols {
        #[command(subcommand)]
        action: Symbols,
    },
    Import {
        #[command(subcommand)]
        action: Import,
    },
    Stacktrace {
        project: String,
        event: String,
    },
    /// Check a local installation or a trusted HTTPS endpoint. Never mutates the server.
    Doctor {
        #[arg(long, requires="project", conflicts_with_all=["online","listen","profile"])]
        sdk: Option<PathBuf>,
        #[arg(long, requires = "sdk")]
        project: Option<String>,
        #[arg(long)]
        profile: Option<PathBuf>,
        #[arg(long, conflicts_with = "listen")]
        online: bool,
        /// Explicitly check one external service. Never forwards the Shnir credential.
        #[arg(long, value_parser=["smelter","lode"], requires_all=["online","profile"])]
        peer: Option<String>,
        #[arg(long, requires = "peer")]
        peer_token_file: Option<PathBuf>,
        #[arg(long)]
        listen: Option<SocketAddr>,
    },
    /// Redacted JSON diagnostics for the host administrator.
    ServerStatus,
    /// Host only. Plan or delete an archived project from a stopped instance.
    Purge {
        project: String,
        #[arg(long)]
        approve: Option<String>,
    },
    Whoami,
    /// Project queue and last 50 audit records, without payloads or credentials.
    Maintenance {
        project: String,
    },
    Capabilities,
    Mcp,
    Projects {
        #[command(subcommand)]
        action: Projects,
    },
    Token {
        #[command(subcommand)]
        action: Token,
    },
    Issues {
        #[command(subcommand)]
        action: Issues,
    },
    Events {
        #[command(subcommand)]
        action: Events,
    },
    Send {
        project: String,
        file: PathBuf,
    },
    Upload {
        project: String,
        event: String,
        file_id: String,
        file: PathBuf,
    },
    /// Compare exact revisions through local Git and Lode clients.
    Changes {
        project: String,
        base: String,
        build: String,
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        publish: bool,
    },
    /// Local only. No shell or workspace access over MCP.
    Beads {
        #[command(flatten)]
        options: bridge::BeadsOptions,
    },
    /// Read one stack frame's line from pinned Git or Lode sources locally.
    Source {
        #[command(flatten)]
        options: bridge::SourceOptions,
    },
    /// Review a trusted POTaskUHA qa.get export, then apply the exact preview.
    Potask {
        project: String,
        issue: String,
        build: String,
        file: PathBuf,
        #[arg(long)]
        instance: String,
        #[arg(long)]
        approve: Option<String>,
    },
    Review {
        project: String,
        proposal: String,
        decision: String,
        #[arg(long)]
        revision: i64,
        #[arg(long)]
        reason: String,
    },
    Qa {
        project: String,
        build: String,
        #[arg(long)]
        channel: String,
        #[arg(long, default_value = "game")]
        environment: String,
    },
    Op {
        name: String,
        #[arg(long)]
        input: Option<PathBuf>,
    },
    Cleanup {
        #[arg(long)]
        apply: bool,
    },
    Stats {
        project: String,
    },
}
#[derive(Subcommand)]
enum Builds {
    Register {
        project: String,
        file: PathBuf,
    },
    Show {
        project: String,
        build: String,
    },
    Assign {
        project: String,
        build: String,
        channel: String,
    },
}
#[derive(Subcommand)]
enum Symbols {
    Upload {
        project: String,
        build: String,
        file: PathBuf,
    },
    Inspect {
        file: PathBuf,
    },
}
#[derive(Subcommand)]
enum Import {
    Smelter {
        project: String,
        dir: PathBuf,
        #[arg(long, required_unless_present = "profile", conflicts_with = "profile")]
        instance: Option<String>,
        #[arg(long, conflicts_with = "profile")]
        ci_project: Option<String>,
        /// Use the configured Smelter instance and project, checking the Shnir origin first.
        #[arg(long)]
        profile: Option<PathBuf>,
        #[arg(long)]
        source_commit: Option<String>,
    },
}
#[derive(Subcommand)]
enum Projects {
    List,
    Create {
        id: String,
        name: String,
    },
    Archive {
        id: String,
        #[arg(long)]
        restore: bool,
    },
}
#[derive(Subcommand)]
enum Token {
    /// Manage an existing read-only agent owned by this maintainer.
    Maintain {
        project: String,
        actor: String,
        #[arg(long)]
        approve: String,
        #[arg(long, required_unless_present = "revoke", conflicts_with = "revoke")]
        out: Option<PathBuf>,
        #[arg(long)]
        revoke: bool,
    },
    Issue {
        project: String,
        actor: String,
        role: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        raw: bool,
        #[arg(long)]
        propose: bool,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        trusted_sessions: bool,
        #[arg(long)]
        rotate: bool,
        #[arg(long, default_value_t = 30)]
        days: u16,
    },
    Revoke {
        project: String,
        actor: String,
    },
}
#[derive(Subcommand)]
enum Issues {
    List {
        project: String,
        #[arg(long)]
        status: Option<String>,
    },
    Show {
        project: String,
        id: String,
    },
    Update {
        project: String,
        id: String,
        status: String,
        #[arg(long)]
        revision: i64,
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        fix_build_id: Option<String>,
    },
}
#[derive(Subcommand)]
enum Events {
    Show { project: String, id: String },
    Reprocess { project: String, id: String },
}

fn private_dir(root: &Path) -> Result<()> {
    ensure!(!root.exists(), "data directory already exists");
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(root)?;
    }
    #[cfg(windows)]
    {
        fs::create_dir(root)?;
        let who = std::process::Command::new("whoami.exe")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()?;
        let s = String::from_utf8_lossy(&who.stdout);
        let sid = s.trim().rsplit(',').next().unwrap_or("").trim_matches('"');
        ensure!(
            sid.starts_with("S-1-")
                && std::process::Command::new("icacls.exe")
                    .arg(root)
                    .args(["/inheritance:r", "/grant:r", &format!("*{sid}:(OI)(CI)F")])
                    .output()?
                    .status
                    .success(),
            "cannot secure data directory"
        );
    }
    Ok(())
}
async fn init(root: &Path) -> Result<V> {
    private_dir(root)?;
    provision(root).await
}
async fn provision(root: &Path) -> Result<V> {
    let cert = rcgen::generate_simple_self_signed(vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ])?;
    secret_file(&root.join("cert.pem"), cert.cert.pem().as_bytes())?;
    secret_file(
        &root.join("key.pem"),
        cert.signing_key.serialize_pem().as_bytes(),
    )?;
    let token = format!("shn_{}{}", uid(), uid());
    let store = Store::open(root).await?;
    store.bootstrap(&token).await?;
    secret_file(&root.join("admin.token"), token.as_bytes())?;
    store.db.close().await;
    Ok(json!({"data_dir":root,"certificate":"cert.pem","key_file":"admin.token"}))
}
async fn serve(
    root: &Path,
    listen: SocketAddr,
    max_events: i64,
    quota_mib: i64,
    ue_project: Vec<String>,
    mcp_origin: Vec<String>,
    psina_stdio: bool,
) -> Result<()> {
    if psina_stdio {
        use std::io::IsTerminal;
        ensure!(
            !std::io::stdin().is_terminal() && !std::io::stdout().is_terminal(),
            "private pipes required"
        );
    }
    ensure!(
        ue_project.iter().all(|p| shnir_protocol::id(p)),
        "invalid Unreal project"
    );
    ensure!(
        max_events > 0 && quota_mib > 0 && quota_mib < 1 << 40,
        "invalid limits"
    );
    for origin in &mcp_origin {
        let u = url::Url::parse(origin)?;
        ensure!(
            u.scheme() == "https" && u.origin().ascii_serialization() == *origin,
            "expected exact HTTPS origin"
        );
    }
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(
        root.join("cert.pem"),
        root.join("key.pem"),
    )
    .await?;
    let app = App {
        store: Arc::new(Store::open(root).await?),
        uploads: Arc::new(tokio::sync::Semaphore::new(4)),
        max_events,
        quota: quota_mib << 20,
    };
    let server = http::Server {
        app: app.clone(),
        mcp_origins: mcp_origin.into(),
        ue_projects: ue_project.into(),
        limits: Default::default(),
    };
    let router = axum::Router::new().fallback(http::route).with_state(server);
    let handle = axum_server::Handle::new();
    let stop = handle.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        stop.graceful_shutdown(Some(Duration::from_secs(5)));
    });
    let alerts = app.clone();
    tokio::spawn(async move {
        loop {
            let _ = alerts.alerts_tick().await;
            tokio::time::sleep(Duration::from_secs(2)).await
        }
    });
    let worker = app.clone();
    let jobs = tokio::spawn(async move {
        let mut next = 0;
        loop {
            let t = shnir_store::now();
            if t >= next {
                next = t + match worker.cleanup(t, false).await {
                    Ok(_) => 86400,
                    Err(_) => {
                        eprintln!("Cleanup unavailable, retrying in one minute");
                        60
                    }
                };
            }
            if !matches!(worker.work(t).await, Ok(true)) {
                tokio::time::sleep(Duration::from_millis(100)).await
            }
        }
    });
    eprintln!("Shnir HTTPS {listen}");
    let adapter = if psina_stdio {
        let control = handle.clone();
        let backend = app.clone();
        Some(tokio::spawn(async move {
            let _ = psina::run(&backend).await;
            control.graceful_shutdown(Some(Duration::from_secs(3)));
        }))
    } else {
        None
    };
    let r = axum_server::bind_rustls(listen, tls)
        .handle(handle)
        .serve(router.into_make_service())
        .await;
    jobs.abort();
    if let Some(task) = adapter {
        task.abort();
    }
    app.db().close().await;
    r?;
    Ok(())
}
struct Remote {
    client: Client,
    url: String,
    key: String,
    session: String,
}
impl Remote {
    fn new(c: &Cli) -> Result<Self> {
        let url = url::Url::parse(&c.server)?;
        ensure!(
            url.scheme() == "https"
                && url.path() == "/"
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "expected HTTPS origin"
        );
        let pem = fs::read(c.ca.clone().unwrap_or_else(|| c.data_dir.join("cert.pem")))?;
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(40))
            .tls_built_in_root_certs(false)
            .add_root_certificate(reqwest::Certificate::from_pem(&pem)?)
            .build()?;
        let key = fs::read_to_string(
            c.token_file
                .as_ref()
                .context("set --token-file explicitly")?,
        )?
        .trim()
        .to_owned();
        Ok(Self {
            client,
            url: format!("{}/api/v1", c.server.trim_end_matches('/')),
            key,
            session: uid(),
        })
    }
    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.url))
            .bearer_auth(&self.key)
            .header("x-shnir-session", &self.session)
    }
    async fn call(&self, name: String, args: V, mcp: bool) -> Result<V> {
        ensure!(
            shnir_protocol::OPS.iter().any(|o| o["name"] == name),
            "unknown operation"
        );
        let mut r = self
            .request(Method::POST, &format!("/operations/{name}"))
            .json(&args);
        if mcp {
            r = r.header("x-shnir-mcp", "1");
        }
        Ok(r.send().await?.json().await?)
    }
    async fn mcp(&self) -> Result<()> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
        let mut input = BufReader::new(tokio::io::stdin());
        let mut initialized = false;
        loop {
            let mut buf = Vec::new();
            if (&mut input)
                .take(262145)
                .read_until(b'\n', &mut buf)
                .await?
                == 0
            {
                break;
            }
            ensure!(buf.len() <= 262144, "request too large");
            let reply = match shnir_protocol::parse(&buf) {
                Ok(r) => shnir_mcp::handle(r, &mut initialized, |n, v| self.call(n, v, true)).await,
                Err(_) => Some(
                    json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON"}}),
                ),
            };
            if let Some(v) = reply {
                println!("{v}")
            }
        }
        Ok(())
    }
}
fn read(p: &Path) -> Result<V> {
    shnir_protocol::parse(&fs::read(p)?)
}
async fn run(c: Cli) -> Result<Option<V>> {
    use Command::*;
    let root = &c.data_dir;
    match c.cmd {
        Purge {
            ref project,
            ref approve,
        } => {
            ensure!(root.join("shnir.db").is_file(), "missing database");
            let token =
                fs::read_to_string(c.token_file.as_ref().context("admin token file required")?)?;
            let Ok(store) = Store::open(root).await else {
                return Ok(Some(
                    json!({"error":{"code":"store_unavailable","next":"stop_service_and_check_database"}}),
                ));
            };
            let app = App {
                store: Arc::new(store),
                uploads: Arc::new(tokio::sync::Semaphore::new(1)),
                quota: 0,
                max_events: 0,
            };
            let result = async {
                let actor = app.auth(token.trim(), false, "local").await?;
                app.purge(&actor, project, approve.as_deref()).await
            }
            .await;
            app.db().close().await;
            return Ok(Some(
                result.unwrap_or_else(|e| json!({"error":{"code":e.1}})),
            ));
        }
        Setup(ref options) => return Ok(Some(setup::run(root, options))),
        StageDeploy => {
            deploy::offline(root).await?;
            return Ok(Some(json!({"ok":true})));
        }
        PrepareCandidate => {
            ensure!(root.join("shnir.db").is_file(), "missing database");
            let store = Store::open(root).await?;
            let integrity: String = sqlx::query_scalar("PRAGMA quick_check")
                .fetch_one(&store.db)
                .await?;
            ensure!(
                integrity == "ok"
                    && sqlx::query("PRAGMA foreign_key_check")
                        .fetch_optional(&store.db)
                        .await?
                        .is_none(),
                "integrity"
            );
            store.db.close().await;
            return Ok(Some(json!({"ok":true,"schema":5})));
        }
        Backup { directory } => {
            return Ok(Some(backup::report(
                "backup",
                backup::create(root, &directory).await,
            )));
        }
        VerifyBackup { directory } => {
            return Ok(Some(backup::report(
                "verify",
                backup::verify(&directory, None).await,
            )));
        }
        Restore { directory, approve } => {
            return Ok(Some(backup::report(
                "restore",
                backup::restore(&directory, root, &approve).await,
            )));
        }
        Symbols {
            action: self::Symbols::Inspect { ref file },
        } => return Ok(Some(shnir_win::identity(file))),
        Deploy {
            mode,
            ref config,
            ref approve,
        } => {
            return Ok(Some(
                deploy::run(root, mode, config, approve.as_deref()).await,
            ));
        }
        Probe { ref project } => {
            ensure!(shnir_protocol::id(project), "invalid project");
            let r = Remote::new(&c)?;
            return Ok(Some(
                r.request(Method::POST, &format!("/projects/{project}/probe"))
                    .json(&json!({"schema_version":1,"kind":"diagnostic"}))
                    .send()
                    .await?
                    .json()
                    .await?,
            ));
        }
        Doctor {
            ref sdk,
            ref project,
            ref profile,
            ref peer,
            ref peer_token_file,
            online,
            listen,
        } => {
            return Ok(Some(if let (Some(name), Some(file)) = (peer, profile) {
                doctor::peer(&c, name, file, peer_token_file.as_deref()).await
            } else if let Some(dir) = sdk {
                doctor::sdk(&c, dir, project.as_deref().unwrap_or_default())
            } else {
                doctor::check(&c, profile.as_deref(), online, listen).await
            }));
        }
        Init if root.exists() => {
            return Ok(Some(
                json!({"error":{"code":"data_dir_exists","next":"doctor"}}),
            ));
        }
        Init => return Ok(Some(init(root).await?)),
        Serve {
            psina_stdio,
            listen,
            max_events,
            quota_mib,
            ue_project,
            mcp_origin,
        } => {
            serve(
                root,
                listen,
                max_events,
                quota_mib,
                ue_project,
                mcp_origin,
                psina_stdio,
            )
            .await?;
            return Ok(None);
        }
        _ => {}
    }
    let r = Remote::new(&c)?;
    let get = |s: &str| r.request(Method::GET, s);
    let post = |s: &str| r.request(Method::POST, s);
    let mut save = None;
    let request = match c.cmd {
        Builds { action } => match action {
            self::Builds::Register { project, file } => {
                post(&format!("/projects/{project}/builds")).json(&read(&file)?)
            }
            self::Builds::Show { project, build } => {
                get(&format!("/projects/{project}/builds/{build}"))
            }
            self::Builds::Assign {
                project,
                build,
                channel,
            } => post(&format!("/projects/{project}/channels"))
                .json(&json!({"channel":channel,"build_id":build})),
        },
        Symbols {
            action:
                self::Symbols::Upload {
                    project,
                    build,
                    file,
                },
        } => return Ok(Some(smelter::upload(&r, &project, &build, &file).await?)),
        Import {
            action:
                self::Import::Smelter {
                    project,
                    dir,
                    instance,
                    ci_project,
                    profile,
                    source_commit,
                },
        } => {
            let profile = if let Some(file) = profile {
                let Ok(v) = doctor::profile_from_file(&file) else {
                    return Ok(Some(json!({"error":{"code":"invalid_profile"}})));
                };
                if v["shnir"]["origin"]
                    .as_str()
                    .map(|s| s.trim_end_matches('/'))
                    != Some(c.server.trim_end_matches('/'))
                    || v["shnir"]["project_id"] != project
                    || v["smelter"].is_null()
                {
                    return Ok(Some(json!({"error":{"code":"profile_mismatch"}})));
                }
                v
            } else {
                V::Null
            };
            return Ok(Some(
                smelter::import(
                    &r,
                    &project,
                    &dir,
                    instance
                        .as_deref()
                        .or_else(|| profile["smelter"]["instance"].as_str())
                        .context("missing instance")?,
                    ci_project
                        .as_deref()
                        .or_else(|| profile["smelter"]["project"].as_str())
                        .unwrap_or(&project),
                    source_commit,
                    &profile["lode"],
                )
                .await?,
            ));
        }
        Stacktrace { project, event } => {
            get(&format!("/projects/{project}/events/{event}/stacktrace"))
        }
        Mcp => {
            r.mcp().await?;
            return Ok(None);
        }
        Changes{project,base,build,config,publish}=>return Ok(Some(bridge::changes(&r,&project,&base,&build,&config,publish).await?)),
        Beads{options}=>return Ok(Some(bridge::beads(&r,options).await?)),
        Qa{project,build,channel,environment}=>return Ok(Some(r.call("get_crash_statistics".into(),json!({"project_id":project,"build_id":build,"channel":channel,"environment":environment,"source":"trusted"}),false).await?)),
        Source{options}=>return Ok(Some(bridge::source(&r,options).await?)),
        Potask{project,issue,build,file,instance,approve}=>{
           ensure!(shnir_protocol::id(&project),"invalid project");
           let export=read(&file)?;
           let qa=bridge::qa_export(&export,&instance,&project,&issue)?;
           post(&format!("/projects/{project}/potask")).json(&json!({"issue_id":issue,"build_id":build,"instance":instance,"qa":qa,"approve":approve}))
        },
        Review{project,proposal,decision,revision,reason}=>{
           ensure!(shnir_protocol::id(&project),"invalid project");
           post(&format!("/projects/{project}/review")).json(&json!({"proposal_id":proposal,"decision":decision,"revision":revision,"reason":reason}))
        },
        Op { name, input } => {
            return Ok(Some(
                r.call(
                    name,
                    input.map(|p| read(&p)).transpose()?.unwrap_or(json!({})),
                    false,
                )
                .await?,
            ));
        }
        Whoami => get("/access"),
        ServerStatus => get("/storage"),
        Maintenance { project } => {
            ensure!(shnir_protocol::id(&project),"invalid project");
            get(&format!("/projects/{project}/maintenance"))
        },
        Capabilities => get("/capabilities"),
        Cleanup { apply } => post("/cleanup").json(&json!({"dry_run":!apply})),
        Stats { project } => get(&format!("/projects/{project}/stats")),
        Projects { action } => match action {
            self::Projects::List => get("/projects"),
            self::Projects::Create { id, name } => {
                post("/projects").json(&json!({"project_id":id,"name":name}))
            }
            self::Projects::Archive { id, restore } => r
                .request(Method::PATCH, &format!("/projects/{id}"))
                .json(&json!({"archived":!restore})),
        },
        Token { action } => match action {
            self::Token::Maintain {project,actor,approve,out,revoke} => {
                ensure!(shnir_protocol::id(&project) && shnir_protocol::id(&actor) && actor==approve,"check project and approval");
                if let Some(path)=out {
                    ensure!(matches!(path.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound),"output exists or inaccessible");
                    let parent=path.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new("."));
                    let probe=parent.join(format!(".shnir-write-{}",uid()));
                    secret_file(&probe,b"")?;
                    fs::remove_file(probe)?;
                    save=Some(path);
                }
                post(&format!("/projects/{project}/maintenance")).json(&json!({"actor_id":actor,"approve":approve,"action":if revoke{"revoke"}else{"rotate_key"}}))
            }
            self::Token::Issue {
                project,
                actor,
                role,
                out,
                owner,
                raw,
                propose,
                provider,
                trusted_sessions,
                rotate,
                days,
            } => {
                ensure!(!out.exists(), "output exists");
                save = Some(out);
                post(&format!("/projects/{project}/credentials")).json(&json!({"actor_id":actor,"role":role,"owner":owner,"raw":raw,"propose":propose,"provider":provider,"trusted_sessions":trusted_sessions,"rotate":rotate,"expires":shnir_store::now()+i64::from(days)*86400}))
            }
            self::Token::Revoke { project, actor } => r.request(
                Method::DELETE,
                &format!("/projects/{project}/credentials/{actor}"),
            ),
        },
        Issues { action } => match action {
            self::Issues::List { project, status } => {
                get(&format!("/projects/{project}/issues")).query(&[("status", status)])
            }
            self::Issues::Show { project, id } => get(&format!("/projects/{project}/issues/{id}")),
            self::Issues::Update {
                project,
                id,
                status,
                revision,
                owner,
                fix_build_id,
            } => r
                .request(Method::PATCH, &format!("/projects/{project}/issues/{id}"))
                .header("if-match", revision)
                .json(&json!({"status":status,"owner":owner,"fix_build_id":fix_build_id})),
        },
        Events { action } => match action {
            self::Events::Show { project, id } => get(&format!("/projects/{project}/events/{id}")),
            self::Events::Reprocess { project, id } => {
                post(&format!("/projects/{project}/events/{id}/reprocess"))
            }
        },
        Send { project, file } => post(&format!("/projects/{project}/events")).json(&read(&file)?),
        Upload {
            project,
            event,
            file_id,
            file,
        } => {
            let f = tokio::fs::File::open(file).await?;
            r.request(
                Method::PUT,
                &format!("/projects/{project}/events/{event}/attachments/{file_id}"),
            )
            .header("content-length", f.metadata().await?.len())
            .body(f)
        }
        _ => bail!("unsupported"),
    };
    let mut v: V = request.send().await?.json().await?;
    if let Some(path) = save
        && let Some(token) = v.get_mut("token").map(V::take)
    {
        secret_file(
            &path,
            token.as_str().context("invalid token response")?.as_bytes(),
        )?;
        v["key_file"] = json!(path)
    }
    Ok(Some(v))
}
#[tokio::main]
async fn main() -> std::process::ExitCode {
    let c = match Cli::try_parse() {
        Ok(c) => c,
        Err(err) if err.use_stderr() && std::env::args_os().any(|a| a == "--json") => {
            println!(
                "{}",
                json!({"schema_version":1,"error":{"code":"invalid_arguments","next":"help"}})
            );
            return std::process::ExitCode::from(2);
        }
        Err(err) => err.exit(),
    };
    let machine = c.json;
    let v = match run(c).await {
        Ok(Some(v)) => v,
        Ok(None) => return std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e:#}");
            json!({"error":{"code":if e.is::<reqwest::Error>(){"unavailable"}else{"local_error"}}})
        }
    };
    if machine {
        println!("{v}")
    } else {
        println!("{v:#}")
    }
    std::process::ExitCode::from(match v["error"]["code"].as_str() {
        None => 0,
        Some(
            "invalid_payload"
            | "too_large"
            | "unsupported_version"
            | "hash_mismatch"
            | "use_smaller_page",
        ) => 2,
        Some("permission_denied" | "unauthenticated") => 3,
        Some("not_found") => 4,
        Some(
            "revision_conflict" | "idempotency_conflict" | "already_exists" | "cursor_expired",
        ) => 5,
        Some(
            "unavailable" | "rate_limited" | "storage_full" | "storage_error" | "project_quota"
            | "busy" | "timeout",
        ) => 6,
        _ => 1,
    })
}
