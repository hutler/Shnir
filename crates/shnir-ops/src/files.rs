use super::*;
use shnir_store::has_space;
use std::path::PathBuf;
use tokio::fs;
impl App {
    pub async fn file_meta(&self, p: &str, id: &str, fid: &str) -> Result<(u64, String)> {
        let r =
            q("SELECT size,sha FROM files WHERE project=? AND id=? AND fid=? AND state!='expired'")
                .bind(p)
                .bind(id)
                .bind(fid)
                .fetch_optional(self.db())
                .await?
                .ok_or(MISSING)?;
        let n = r.get::<i64, _>("size") as u64;
        if !has_space(&self.store.root, n).unwrap_or(false) {
            return Err(Fault(507, "storage_full"));
        }
        Ok((n, r.get("sha")))
    }
    pub async fn put(&self, p: &str, id: &str, fid: &str, tmp: &std::path::Path) -> Result<u16> {
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let row = q(
            "SELECT state,size FROM files WHERE project=? AND id=? AND fid=? AND state!='expired'",
        )
        .bind(p)
        .bind(id)
        .bind(fid)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(MISSING)?;
        if row.get::<&str, _>("state") == "available" {
            return Ok(200);
        }
        let taken: i64 =
            scalar("SELECT coalesce(sum(size),0) FROM files WHERE project=? AND state='available'")
                .bind(p)
                .fetch_one(&mut *tx)
                .await?;
        if taken + row.get::<i64, _>("size") > self.quota {
            return Err(Fault(507, "project_quota"));
        }
        let name = uid();
        fs::rename(tmp, self.store.root.join("blobs").join(&name)).await?;
        q("UPDATE files SET path=?,state='available' WHERE project=? AND id=? AND fid=?")
            .bind(name)
            .bind(p)
            .bind(id)
            .bind(fid)
            .execute(&mut *tx)
            .await?;
        q("INSERT INTO jobs(project,id) VALUES(?,?) ON CONFLICT(project,id) DO UPDATE SET lease=NULL,until=0,tries=0")
            .bind(p)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(201)
    }
    pub async fn download(&self, a: &Actor, p: &str, id: &str, fid: &str) -> Result<PathBuf> {
        self.check(a, p, "read").await?;
        if !a.allow("raw.read") && !a.allow("feedback.image") {
            return Err(DENY);
        }
        let row=q("SELECT f.kind,e.accepted,f.path FROM files f JOIN events e ON e.project=f.project AND e.id=f.id WHERE f.project=? AND f.id=? AND f.fid=? AND f.state='available'").bind(p).bind(id).bind(fid).fetch_optional(self.db()).await?.ok_or(MISSING)?;
        if row.get::<&str, _>("kind") == "screenshot" {
            if !a.allow("feedback.image") {
                return Err(DENY);
            }
            if row.get::<i64, _>("accepted") <= now() - 7 * 86400 {
                return Err(MISSING);
            }
        } else if !a.allow("raw.read") {
            return Err(DENY);
        }
        let name = row.get::<Option<&str>, _>("path").ok_or(MISSING)?;
        let path = self.store.root.join("blobs").join(name);
        if !fs::symlink_metadata(&path).await.is_ok_and(|m| m.is_file()) {
            return Err(MISSING);
        }
        self.audit(a, "download", p, &format!("{id}/{fid}")).await?;
        Ok(path)
    }
    pub async fn cleanup(&self, t: i64, dry: bool) -> Result<V> {
        let _guard = if dry {
            None
        } else {
            Some(
                shnir_store::retention_lock(&self.store.root)
                    .map_err(|_| Fault(503, "retention_unavailable"))?,
            )
        };
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let rows=q("SELECT f.rowid AS rid,f.path,f.size FROM files f JOIN events e ON e.id=f.id AND f.project=e.project WHERE f.state!='expired' AND e.accepted<=?-86400*(CASE WHEN f.kind='screenshot' THEN 7 ELSE 14 END) AND NOT EXISTS(SELECT 1 FROM jobs j WHERE j.project=e.project AND j.id=e.id)").bind(t).fetch_all(&mut *tx).await?;
        let mut bytes = 0;
        for r in &rows {
            if r.get::<Option<String>, _>("path").is_some() {
                bytes += r.get::<i64, _>("size");
            }
            if !dry {
                q("UPDATE files SET state='expired',path=NULL WHERE rowid=?")
                    .bind(r.get::<i64, _>("rid"))
                    .execute(&mut *tx)
                    .await?;
            }
        }
        let count:i64=scalar("SELECT count(*) FROM events e WHERE payload IS NOT NULL AND accepted<=?-2592000 AND NOT EXISTS(SELECT 1 FROM jobs j WHERE j.project=e.project AND j.id=e.id)").bind(t).fetch_one(&mut *tx).await?;
        if !dry {
            q("DELETE FROM traces WHERE EXISTS(SELECT 1 FROM events e WHERE e.project=traces.project AND e.id=traces.id AND e.accepted<=?-2592000 AND NOT EXISTS(SELECT 1 FROM jobs WHERE jobs.project=e.project AND jobs.id=e.id))").bind(t).execute(&mut *tx).await?;
            q("UPDATE events SET payload=NULL,state='expired' WHERE accepted<=?-2592000 AND NOT EXISTS(SELECT 1 FROM jobs WHERE jobs.project=events.project AND jobs.id=events.id)").bind(t).execute(&mut *tx).await?;
            q("DELETE FROM events WHERE accepted<=?-7776000 AND payload IS NULL")
                .bind(t)
                .execute(&mut *tx)
                .await?;
            q("DELETE FROM sessions WHERE expires<=?")
                .bind(t)
                .execute(&mut *tx)
                .await?;
            q("DELETE FROM audit WHERE at<=?-15552000")
                .bind(t)
                .execute(&mut *tx)
                .await?;
            if count > 0 || !rows.is_empty() {
                q("UPDATE projects SET generation=generation+1")
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        if !dry {
            for r in &rows {
                if let Some(name) = r.get::<Option<String>, _>("path") {
                    let _ = fs::remove_file(self.store.root.join("blobs").join(name)).await;
                }
            }
            for dir in ["blobs", "staging"] {
                let mut list = fs::read_dir(self.store.root.join(dir)).await?;
                while let Some(entry) = list.next_entry().await? {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.len() != 32
                        || !name.bytes().all(|c| c.is_ascii_hexdigit())
                        || !entry.file_type().await?.is_file()
                    {
                        continue;
                    }
                    if entry
                        .metadata()
                        .await?
                        .modified()?
                        .elapsed()
                        .is_ok_and(|age| age.as_secs() > 3600)
                        && !scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM files WHERE path=?)")
                            .bind(&name)
                            .fetch_one(self.db())
                            .await?
                    {
                        fs::remove_file(entry.path()).await?;
                    }
                }
            }
        }
        Ok(json!({"dry_run":dry,"files":rows.len(),"bytes":bytes,"events":count}))
    }
}
