use super::*;
use shnir_store::{free, has_space, retention_lock};
impl App {
    /// Safe to attach to a support request. Only aggregate values and a fixed set of reason codes.
    pub async fn storage(&self, a: &Actor) -> Result<V> {
        if !a.allow("admin") {
            return Err(DENY);
        }
        let root = &self.store.root;
        let mut counters = json!({});
        let rows = q("SELECT metric,sum(total) n FROM counters GROUP BY metric")
            .fetch_all(self.db())
            .await?;
        for r in rows {
            let metric = r.get::<&str, _>("metric");
            let key = match metric {
                "accepted"
                | "repeated"
                | "rejected_invalid_payload"
                | "rejected_too_large"
                | "rejected_permission_denied"
                | "rejected_project_quota"
                | "rejected_storage_full"
                | "rejected_storage_error"
                | "rejected_rate_limited"
                | "rejected_idempotency_conflict" => metric,
                s if s.starts_with("rejected_") => "rejected_other",
                _ => continue,
            };
            counters[key] = json!(counters[key].as_i64().unwrap_or(0) + r.get::<i64, _>("n"));
        }
        let mut stats = json!({});
        for (name, sql) in [
            ("projects", "SELECT count(*) FROM projects"),
            ("archived", "SELECT count(*) FROM projects WHERE archived=1"),
            ("queued", "SELECT count(*) FROM jobs"),
            (
                "retrying",
                "SELECT count(*) FROM jobs WHERE error IS NOT NULL",
            ),
            (
                "quarantine",
                "SELECT count(*) FROM events WHERE state='quarantine'",
            ),
            (
                "notifications_pending",
                "SELECT count(*) FROM notifications WHERE status='pending'",
            ),
            (
                "notifications_failed",
                "SELECT count(*) FROM notifications WHERE status='failed'",
            ),
            (
                "blob_bytes",
                "SELECT coalesce(sum(size),0) FROM files WHERE state='available'",
            ),
            ("symbol_bytes", "SELECT coalesce(sum(size),0) FROM symbols"),
        ] {
            stats[name] = json!(scalar::<_, i64>(sql).fetch_one(self.db()).await?);
        }
        let preview = self.cleanup(now(), true).await?;
        let bytes = |n: &str| root.join(n).metadata().map(|m| m.len()).unwrap_or_default();
        let result = json!({"schema_version":1,"server_version":env!("CARGO_PKG_VERSION"),"at":stamp(now()),"stats":stats,"counters":counters,"cleanup":preview,
 "disk":{"free_bytes":free(root).ok(),"accepting":has_space(root,0).unwrap_or(false),"db_bytes":bytes("shnir.db"),"wal_bytes":bytes("shnir.db-wal")}});
        self.audit(a, "storage_report", "", "aggregate").await?;
        Ok(result)
    }

    /// Local-only, server stopped. Keep audit history but revoke all project credentials.
    pub async fn purge(&self, a: &Actor, p: &str, approve: Option<&str>) -> Result<V> {
        self.check(a, p, "admin").await?;
        let _guard =
            retention_lock(&self.store.root).map_err(|_| Fault(503, "retention_unavailable"))?;
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let generation: i64 = scalar("SELECT generation FROM projects WHERE id=? AND archived=1")
            .bind(p)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Fault(409, "archive_first"))?;
        let mut counts = json!({});
        let tables = [
            "positions",
            "feed",
            "spending",
            "changes",
            "rule_state",
            "notifications",
            "assignments",
            "build_modules",
            "symbols",
            "builds",
            "history",
            "jobs",
            "files",
            "events",
            "issues",
            "releases",
            "counters",
            "keys",
        ];
        for table in tables {
            counts[table] = json!(
                scalar::<_, i64>(&format!("SELECT count(*) FROM {table} WHERE project=?"))
                    .bind(p)
                    .fetch_one(&mut *tx)
                    .await?
            );
        }
        let epoch: i64 = scalar("SELECT coalesce(max(seq),0) FROM audit WHERE project=?")
            .bind(p)
            .fetch_one(&mut *tx)
            .await?;
        let plan = json!({"project_id":p,"generation":generation,"epoch":epoch,"remove":counts,"expires_at":(now()/900+1)*900,"root":self.store.root.canonicalize()?});
        let fingerprint = hash(plan.to_string());
        let Some(id) = approve else {
            return Ok(json!({"changed":false,"plan":plan,"approve":fingerprint}));
        };
        if id != fingerprint {
            return Err(Fault(409, "stale_plan"));
        }
        let mut paths = Vec::new();
        for (table, folder) in [("files", "blobs"), ("symbols", "symbols")] {
            let names=scalar::<_,String>(&format!("SELECT DISTINCT path FROM {table} WHERE project=? AND path IS NOT NULL AND path NOT IN (SELECT path FROM {table} WHERE project<>? AND path IS NOT NULL)")).bind(p).bind(p).fetch_all(&mut *tx).await?;
            for name in names {
                if name.len() != 32 || !name.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err(Fault(409, "invalid_object_path"));
                }
                paths.push(self.store.root.join(folder).join(name));
            }
        }
        q("DELETE FROM sessions WHERE key_hash IN (SELECT digest FROM keys WHERE project=?)")
            .bind(p)
            .execute(&mut *tx)
            .await?;
        for table in tables {
            q(&format!("DELETE FROM {table} WHERE project=?"))
                .bind(p)
                .execute(&mut *tx)
                .await?;
        }
        q("DELETE FROM projects WHERE id=?")
            .bind(p)
            .execute(&mut *tx)
            .await?;
        q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,'purge',?,?,?,?)").bind(now()).bind(&a.actor).bind(&fingerprint).bind(p).bind(&a.session).bind(&a.request).execute(&mut *tx).await?;
        tx.commit().await?;
        let mut failed = 0;
        for path in paths {
            if let Err(e) = tokio::fs::remove_file(path).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                failed += 1
            }
        }
        Ok(json!({"changed":true,"project_id":p,"removed":counts,"unlinked_failed":failed}))
    }
}
