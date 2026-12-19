use super::*;
use std::path::PathBuf;
use tokio::fs;

fn failure(code: &str) -> V {
    json!({"status":code,"reason":code,"frames":[],"modules":[],"stack_complete":false})
}

impl App {
    pub async fn diagnose(&self, p: &str, id: &str, v: &V) -> Result<Option<V>> {
        let file=q("SELECT path,state FROM files WHERE project=? AND id=? AND kind='minidump' ORDER BY fid LIMIT 1").bind(p).bind(id).fetch_optional(self.db()).await?;
        let Some(file) = file else { return Ok(None) };
        let Some(name) = file.get::<Option<&str>, _>("path") else {
            return Ok(Some(failure(
                if file.get::<&str, _>("state") == "expired" {
                    "dump_expired"
                } else {
                    "dump_pending"
                },
            )));
        };
        let path = self.store.root.join("blobs").join(name);
        if !fs::try_exists(&path).await? {
            return Ok(Some(failure("dump_missing")));
        }
        let rows=q("SELECT s.path,s.size FROM symbols s JOIN build_modules m USING(project,debug_id) WHERE s.project=? AND m.build=? ORDER BY s.debug_id,s.kind LIMIT 65").bind(p).bind(v["build_id"].as_str()).fetch_all(self.db()).await?;
        if rows.len() > 64 || rows.iter().map(|r| r.get::<i64, _>("size")).sum::<i64>() > 8i64 << 30
        {
            return Ok(Some(failure("symbol_budget_exceeded")));
        }
        let files: Vec<PathBuf> = rows
            .iter()
            .map(|r| {
                self.store
                    .root
                    .join("symbols")
                    .join(r.get::<&str, _>("path"))
            })
            .collect();
        let mut trace = tokio::task::spawn_blocking(move || shnir_win::inspect(&path, &files))
            .await
            .unwrap_or_else(|_| failure("worker_failed"));
        for k in ["frames", "modules"] {
            if !trace[k].is_array() {
                trace[k] = json!([])
            }
        }
        if !trace["reason"].is_string() {
            trace["reason"] = trace["status"].clone()
        }
        trace["worker_version"] = json!(env!("CARGO_PKG_VERSION"));
        Ok(Some(trace))
    }
    pub async fn trace(&self, p: &str, id: &str) -> Result<V> {
        let r=q("SELECT e.payload,t.current,t.version FROM events e LEFT JOIN traces t ON e.id=t.id AND e.project=t.project WHERE e.project=? AND e.id=?").bind(p).bind(id).fetch_optional(self.db()).await?.ok_or(MISSING)?;
        let data: V = serde_json::from_str(
            r.get::<Option<&str>, _>("payload")
                .ok_or(Fault(410, "expired"))?,
        )
        .map_err(|_| BAD)?;
        if data["kind"] == "feedback" {
            return Err(DENY);
        }
        let mut out: V = if let Some(current) = r.get::<Option<&str>, _>("current") {
            serde_json::from_str(current).map_err(|_| BAD)?
        } else if let Some(frames) = data["exception"]["frames"].as_array() {
            json!({"frames":frames,"modules":[],"status":"reported","reason":"client_frames"})
        } else {
            failure(
                if data["attachments"]
                    .as_array()
                    .is_some_and(|x| x.iter().any(|f| f["kind"] == "minidump"))
                {
                    "pending"
                } else {
                    "no_dump"
                },
            )
        };
        out["project_id"] = json!(p);
        out["event_id"] = json!(id);
        out["build_id"] = data["build_id"].clone();
        out["version"] = json!(r.get::<Option<i64>, _>("version").unwrap_or(0));
        out["recommendation"] = json!(match out["reason"].as_str().unwrap_or_default() {
            "symbols_missing" | "symbols_mismatch" | "line_missing" | "project_frame_missing" =>
                "verify_build_and_publish_matching_image_and_pdb",
            "unsupported_platform" | "isolation_unavailable" => "use_isolated_win64_worker",
            "invalid_dump" | "dump_missing" | "dump_pending" => "verify_dump_and_checksum",
            "ok" | "client_frames" => "none",
            _ => "check_capture",
        });
        Ok(out)
    }
}
pub fn enrich(v: &mut V, t: &V) {
    if let Some(code) = t["exception_code"].as_str() {
        v["exception"]["type"] = json!(code)
    }
    if let Some(frames) = t["frames"].as_array().filter(|x| !x.is_empty()) {
        v["exception"]["frames"] = json!(frames);
        if let Some(f) = frames.iter().find(|f| f["project"] == true) {
            v["exception"]["module"] = f["module"].clone()
        }
    }
}
