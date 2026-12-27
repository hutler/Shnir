#![forbid(unsafe_code)]
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    time::Duration,
};
pub fn uid() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
pub fn hash(b: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(b))
}
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
pub fn free(dir: &Path) -> Result<u64> {
    Ok(fs4::available_space(dir)?)
}
pub fn has_space(dir: &Path, n: u64) -> Result<bool> {
    Ok(free(dir)?.saturating_sub(n) >= (2 << 30).max(fs4::total_space(dir)? / 20))
}
/// Retention and snapshot copy must not unlink the same immutable object concurrently.
pub fn retention_lock(root: &Path) -> Result<File> {
    let guard = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("retention.lock"))?;
    guard.try_lock().context("retention or backup active")?;
    Ok(guard)
}
pub fn secret_file(p: &Path, b: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut opts = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.write(true).create_new(true).open(p)?;
    f.write_all(b)?;
    f.sync_all()?;
    Ok(())
}
pub struct Store {
    pub db: SqlitePool,
    pub root: PathBuf,
    _lock: File,
}
impl Store {
    pub async fn open(root: &Path) -> Result<Self> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .read(true)
            .open(root.join("server.lock"))?;
        lock.try_lock().context("Directory in use")?;
        let opts = SqliteConnectOptions::new()
            .filename(root.join("shnir.db"))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            // SQLite allocates a separate page cache for every pooled connection.
            // Negative cache_size is a target in KiB, independent of page size.
            .pragma("cache_size", "-512")
            .foreign_keys(true)
            .synchronous(SqliteSynchronous::Full)
            .busy_timeout(Duration::from_secs(8));
        let db = SqlitePoolOptions::new()
            .max_connections(6)
            // Keep active local connections (and their caches) across long runs.
            // The idle timeout still retires connections used only during bursts.
            .max_lifetime(None)
            .connect_with(opts)
            .await?;
        let version: i64 = sqlx::query_scalar("PRAGMA user_version")
            .fetch_one(&db)
            .await?;
        ensure!(version <= 5, "newer database schema");
        if version == 0 {
            let mut tx = db.begin().await?;
            sqlx::raw_sql(include_str!("schema.sql"))
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        if version < 2 {
            let mut tx = db.begin().await?;
            sqlx::raw_sql(include_str!("diagnostics.sql"))
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        if version < 3 {
            let mut tx = db.begin().await?;
            sqlx::raw_sql(include_str!("investigations.sql"))
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        if version < 4 {
            let mut tx = db.begin().await?;
            sqlx::raw_sql(include_str!("potask.sql"))
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        if version < 5 {
            let mut tx = db.begin().await?;
            sqlx::raw_sql(include_str!("psina.sql"))
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        // A version marker alone is not evidence that the identity migration ran.
        sqlx::query("SELECT l.actor,l.mode,r.digest,s.source FROM psina_links l,psina_retired r,sessions s LIMIT 0")
            .execute(&db)
            .await?;
        // Keep the quota check off multi-kilobyte event payload pages.
        sqlx::query(
            "CREATE INDEX IF NOT EXISTS active_events ON events(project) WHERE payload IS NOT NULL",
        )
        .execute(&db)
        .await?;
        for dir in ["blobs", "staging", "symbols"] {
            let path = root.join(dir);
            std::fs::create_dir_all(&path)?;
            ensure!(path.symlink_metadata()?.is_dir(), "unsafe data directory");
        }
        Ok(Self {
            db,
            root: root.to_path_buf(),
            _lock: lock,
        })
    }
    pub async fn bootstrap(&self, token: &str) -> Result<()> {
        sqlx::query("INSERT INTO keys(digest,actor,role,project,owner,raw,expires) VALUES(?,'admin','admin','','',0,0)").bind(hash(token)).execute(&self.db).await?;
        Ok(())
    }
}
