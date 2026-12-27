//! Local filesystem operations only. Nothing here is exposed to MCP or HTTP.
use super::*;
use sha2::{Digest, Sha256};
use shnir_store::{has_space, hash, retention_lock};
use sqlx::{Connection, Row, SqliteConnection, sqlite::SqliteConnectOptions};
use std::io::{self, Write};

const DB: &str = "shnir.db";
const MANIFEST: &str = "manifest.json";

#[derive(Debug)]
struct Failure(&'static str, &'static str);
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Failure {}

pub fn report(operation: &str, result: Result<V>) -> V {
    let mut out = match result {
        Ok(v) => v,
        Err(e) => {
            let default = match operation {
                "verify" => Failure("invalid_backup", "verify_source_and_checksums"),
                "restore" => Failure("restore_failed", "check_destination_and_space"),
                _ => Failure("backup_failed", "check_storage_and_permissions"),
            };
            let Failure(code, next) = e.downcast_ref::<Failure>().unwrap_or(&default);
            json!({"schema_version":1,"ok":false,"error":{"code":code,"next":next}})
        }
    };
    out["operation"] = json!(operation);
    out
}

fn regular(path: &Path) -> Result<fs::File> {
    ensure!(path.symlink_metadata()?.is_file(), "unsafe backup file");
    Ok(fs::File::open(path)?)
}
fn sum(path: &Path) -> Result<V> {
    let mut sha = Sha256::new();
    let size = io::copy(&mut regular(path)?, &mut sha)?;
    Ok(json!({"size":size,"sha256":format!("{:x}",sha.finalize())}))
}
fn copy(source: &Path, target: &Path) -> Result<()> {
    let mut input = regular(source)?;
    let mut output = fs::File::create_new(target)?;
    io::copy(&mut input, &mut output)?;
    output.flush()?;
    output.sync_all()?;
    Ok(())
}
fn unused(path: &Path) -> Result<()> {
    ensure!(
        matches!(path.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound),
        Failure("destination_exists", "choose_new_directory")
    );
    Ok(())
}
// Publish only complete trees. A failed operation owns exactly its random staging directory.
struct Stage(PathBuf);
impl Stage {
    fn new(dest: &Path) -> Result<Self> {
        unused(dest)?;
        let path = dest.with_file_name(format!(".shnir-stage-{}", uid()));
        private_dir(&path)?;
        let stage = Self(path);
        for dir in ["blobs", "symbols"] {
            fs::create_dir(stage.0.join(dir))?;
        }
        Ok(stage)
    }
    fn publish(mut self, dest: &Path) -> Result<()> {
        unused(dest)?;
        fs::rename(&self.0, dest)?;
        self.0.clear();
        Ok(())
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() && fs::remove_dir_all(&self.0).is_err() {
            eprintln!(
                "Private staging directory needs cleanup: {}",
                self.0.display()
            );
        }
    }
}

async fn connect(root: &Path, readonly: bool, immutable: bool) -> Result<SqliteConnection> {
    let path = root.join(DB);
    ensure!(
        root.symlink_metadata()?.is_dir() && path.symlink_metadata()?.is_file(),
        "invalid database path"
    );
    let options = SqliteConnectOptions::new()
        .filename(path)
        .read_only(readonly)
        .immutable(immutable)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(8));
    Ok(SqliteConnection::connect_with(&options).await?)
}

// Derive the entire file set from SQLite. Never use a path supplied by a manifest.
async fn inventory(root: &Path) -> Result<V> {
    let mut db = connect(root, true, true).await?;
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut db)
        .await?;
    ensure!(
        matches!(version, 4 | 5),
        Failure("unsupported_version", "use_compatible_binary")
    );
    let checks: Vec<String> = sqlx::query_scalar("PRAGMA integrity_check")
        .fetch_all(&mut db)
        .await?;
    ensure!(
        checks == ["ok"]
            && sqlx::query("PRAGMA foreign_key_check")
                .fetch_optional(&mut db)
                .await?
                .is_none(),
        "database integrity error"
    );
    let counts=sqlx::query("SELECT (SELECT count(*) FROM issues) issues,(SELECT count(*) FROM events) events,(SELECT count(*) FROM jobs) jobs,(SELECT count(*) FROM keys)+(SELECT count(*) FROM sessions)+(SELECT count(*) FROM mcp_sessions) credentials")
        .fetch_one(&mut db).await?;
    ensure!(
        counts.get::<i64, _>("credentials") == 0,
        "snapshot contains credentials"
    );
    let mut files = json!({});
    files[DB] = sum(&root.join(DB))?;
    for row in sqlx::query("SELECT 'blobs' kind,path,sha,size FROM files WHERE state='available' UNION ALL SELECT 'symbols',path,sha,size FROM symbols").fetch_all(&mut db).await? {
        let kind=row.try_get::<&str,_>("kind")?;
        let name=row.try_get::<&str,_>("path")?;
        ensure!(name.len()==32 && name.bytes().all(|c|c.is_ascii_hexdigit()),"invalid object name");
        let key=format!("{kind}/{name}");
        let item=json!({"sha256":row.try_get::<String,_>("sha")?,"size":row.try_get::<u64,_>("size")?});
        ensure!(files.get(&key).is_none() || files[&key]==item,"conflicting references");
        files[&key]=item;
    }
    db.close().await?;
    Ok(
        json!({"schema_version":1,"database_version":version,"files":files,
        "counts":{"issues":counts.get::<i64,_>("issues"),"events":counts.get::<i64,_>("events"),"jobs":counts.get::<i64,_>("jobs")}}),
    )
}

fn objects(tree: &V, source: &Path, dest: Option<&Path>) -> Result<()> {
    for directory in ["blobs", "symbols"] {
        ensure!(
            source.join(directory).symlink_metadata()?.is_dir(),
            "unsafe object directory"
        );
    }
    for (name, expected) in tree["files"].as_object().context("missing file list")? {
        if name == DB {
            continue;
        }
        let path = source.join(name);
        let actual = if let Some(root) = dest {
            let target = root.join(name);
            copy(&path, &target)?;
            sum(&target)?
        } else {
            sum(&path)?
        };
        ensure!(&actual == expected, "object checksum mismatch");
    }
    Ok(())
}
fn summary(tree: &V, digest: &str) -> V {
    json!({"schema_version":1,"ok":true,"manifest_sha256":digest,"counts":tree["counts"],
        "files":tree["files"].as_object().map(|m|m.len()),"includes_credentials":false})
}
fn space(tree: &V, root: &Path) -> Result<()> {
    let bytes = tree["files"]
        .as_object()
        .context("missing inventory")?
        .values()
        .try_fold(0u64, |acc, v| acc.checked_add(v["size"].as_u64()?))
        .context("invalid snapshot size")?;
    ensure!(
        has_space(root, bytes)?,
        Failure("storage_full", "check_free_space")
    );
    Ok(())
}
pub async fn create(source: &Path, dest: &Path) -> Result<V> {
    let mut db = connect(source, true, false).await?;
    let _guard =
        retention_lock(source).context(Failure("retention_unavailable", "check_lock_and_retry"))?;
    let stage = Stage::new(dest)?;
    let root = &stage.0;
    ensure!(
        !root.canonicalize()?.starts_with(source.canonicalize()?),
        "backup must be outside data directory"
    );
    let version: i64 = sqlx::query_scalar("PRAGMA user_version")
        .fetch_one(&mut db)
        .await?;
    ensure!(
        matches!(version, 4 | 5),
        Failure("unsupported_version", "use_compatible_binary")
    );
    ensure!(
        has_space(root, source.join(DB).metadata()?.len())?,
        Failure("storage_full", "check_free_space")
    );
    sqlx::query("VACUUM INTO ?")
        .bind(root.join(DB).to_str().context("invalid path")?.to_owned())
        .execute(&mut db)
        .await?;
    db.close().await?;
    let mut snapshot = connect(root, false, false).await?;
    if version == 5 {
        sqlx::raw_sql(
            "PRAGMA secure_delete=ON; DELETE FROM psina_retired; DELETE FROM psina_links;",
        )
        .execute(&mut snapshot)
        .await?;
    }
    sqlx::raw_sql(
        "PRAGMA journal_mode=DELETE; PRAGMA secure_delete=ON;
        DELETE FROM sessions; DELETE FROM mcp_sessions; DELETE FROM keys;
        UPDATE jobs SET lease=NULL,until=0,tries=0,error=NULL;
        UPDATE notifications SET status='local',destination=NULL WHERE status='pending';",
    )
    .execute(&mut snapshot)
    .await?;
    snapshot.close().await?;
    fs::OpenOptions::new()
        .write(true)
        .open(root.join(DB))?
        .sync_all()?;
    let tree = inventory(root).await?;
    space(&tree, root)?;
    objects(&tree, source, Some(root))?;
    let data = serde_json::to_vec_pretty(&tree)?;
    secret_file(&root.join(MANIFEST), &data)?;
    stage.publish(dest)?;
    Ok(summary(&tree, &hash(data)))
}
pub async fn verify(source: &Path, approval: Option<&str>) -> Result<V> {
    ensure!(
        source.symlink_metadata()?.is_dir(),
        "invalid snapshot directory"
    );
    let manifest = sum(&source.join(MANIFEST))?;
    let digest = manifest["sha256"].as_str().context("missing hash")?;
    ensure!(
        approval.is_none_or(|a| a == digest),
        Failure("approval_mismatch", "compare_trusted_manifest_digest")
    );
    let tree = inventory(source).await?;
    ensure!(
        hash(serde_json::to_vec_pretty(&tree)?) == digest,
        "manifest or database mismatch"
    );
    objects(&tree, source, None)?;
    Ok(summary(&tree, digest))
}
pub async fn restore(source: &Path, dest: &Path, approval: &str) -> Result<V> {
    unused(dest)?;
    let mut out = verify(source, Some(approval)).await.map_err(|e| {
        if e.is::<Failure>() {
            e
        } else {
            e.context(Failure("invalid_backup", "verify_source_and_checksums"))
        }
    })?;
    let stage = Stage::new(dest)?;
    let root = &stage.0;
    ensure!(
        !root.canonicalize()?.starts_with(source.canonicalize()?),
        "restore outside snapshot"
    );
    copy(&source.join(DB), &root.join(DB))?;
    let tree = inventory(root).await?;
    ensure!(
        hash(serde_json::to_vec_pretty(&tree)?) == approval,
        "snapshot changed"
    );
    space(&tree, root)?;
    objects(&tree, source, Some(root))?;
    provision(root).await?;
    stage.publish(dest)?;
    out["restored"] = json!(true);
    out["new_credentials"] = json!(true);
    out["external_delivery"] = json!(false);
    Ok(out)
}
