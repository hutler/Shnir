use super::*;

impl App {
    /// Only structured metadata. User text, incoming headers and raw log lines are excluded.
    pub async fn maintenance(&self, a: &Actor, p: &str) -> Result<V> {
        self.check(a, p, "maintenance").await?;
        let jobs = q("SELECT count(*) n, count(CASE WHEN tries>0 THEN 1 END) retried FROM jobs WHERE project=?")
            .bind(p).fetch_one(self.db()).await?;
        let rows = q("SELECT seq,at,actor,action,CASE WHEN action IN ('issue_key','rotate_key','revoke') THEN subject END target FROM audit WHERE project=? ORDER BY seq DESC LIMIT 50")
            .bind(p).fetch_all(self.db()).await?;
        let entries: Vec<_> = rows.iter().map(|r| json!({
            "seq":r.get::<i64,_>("seq"), "at":stamp(r.get("at")),
            "actor_id":r.get::<Option<String>,_>("actor"), "action":r.get::<String,_>("action"),
            "target":r.get::<Option<String>,_>("target")
        })).collect();
        self.audit(a, "maintenance", p, p).await?;
        Ok(json!({"schema_version":1,"project_id":p,"audit":entries,
            "queue":{"total":jobs.get::<i64,_>("n"),"retried":jobs.get::<i64,_>("retried")}}))
    }

    /// Rotate only the secret. Preserve the existing grant including its exact expiry.
    pub async fn maintain_agent(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        self.check(a, p, "maintenance").await?;
        let actor = req(v, "actor_id")?;
        let action = req(v, "action")?;
        if !matches!(action, "rotate_key" | "revoke")
            || v["approve"] != actor
            || v.as_object().is_none_or(|o| o.len() != 4)
        {
            return Err(BAD);
        }
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let row = q("SELECT k.digest,k.expires FROM keys k JOIN keys m ON m.project=k.project AND m.actor=k.owner
            JOIN projects p ON p.id=k.project
            WHERE k.project=? AND k.actor=? AND k.role='agent' AND k.propose=0 AND k.provider='' AND k.raw=0
            AND k.revoked=0 AND k.expires>unixepoch() AND m.role='maintainer' AND m.digest=? AND m.revoked=0
            AND m.expires>unixepoch() AND (p.archived=0 OR ?='revoke')")
            .bind(p).bind(actor).bind(&a.digest).bind(action)
            .fetch_optional(&mut *tx).await?.ok_or(DENY)?;
        let old = row.get::<&str, _>("digest");
        for sql in [
            "DELETE FROM mcp_sessions WHERE digest=?",
            "DELETE FROM sessions WHERE key_hash=?",
        ] {
            q(sql).bind(old).execute(&mut *tx).await?;
        }
        let mut result =
            json!({"actor_id":actor,"action":action,"expires":row.get::<i64,_>("expires")});
        if action == "rotate_key" {
            let token = format!("shn_{}{}", uid(), uid());
            q("UPDATE keys SET digest=? WHERE digest=?")
                .bind(hash(&token))
                .bind(old)
                .execute(&mut *tx)
                .await?;
            result["token"] = json!(token);
        } else {
            q("UPDATE keys SET revoked=1 WHERE digest=?")
                .bind(old)
                .execute(&mut *tx)
                .await?;
            result["revoked"] = json!(true);
        }
        q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,?,?,?,?,?)")
            .bind(now()).bind(&a.actor).bind(action).bind(actor).bind(p).bind(&a.session).bind(&a.request)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(result)
    }
}
