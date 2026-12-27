#![forbid(unsafe_code)]
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value as V, json};
use shnir_protocol::{OPS, id};
use shnir_store::{Store, hash, now, uid};
use sqlx::{Row, SqlitePool, query as q, query_scalar as scalar, sqlite::SqliteRow as RowData};
use std::sync::Arc;
mod analysis;
pub mod builds;
pub mod diagnostics;
mod feedback;
pub mod files;
mod hardware;
pub mod ingest;
mod investigation;
mod maintenance;
mod potask;
pub mod psina;
pub mod read;
mod releases;
mod storage;
#[cfg(test)]
mod tests;
#[derive(Clone, Debug)]
pub struct Fault(pub u16, pub &'static str);
pub type Result<T> = std::result::Result<T, Fault>;
impl From<sqlx::Error> for Fault {
    fn from(e: sqlx::Error) -> Self {
        if e.as_database_error()
            .is_some_and(|x| x.is_unique_violation())
        {
            Self(409, "already_exists")
        } else {
            Self(503, "storage_error")
        }
    }
}
impl From<std::io::Error> for Fault {
    fn from(_: std::io::Error) -> Self {
        Self(507, "storage_full")
    }
}
pub const BAD: Fault = Fault(400, "invalid_payload");
pub const DENY: Fault = Fault(403, "permission_denied");
pub const MISSING: Fault = Fault(404, "not_found");
pub const UNAUTH: Fault = Fault(401, "unauthenticated");
pub fn req<'a>(v: &'a V, k: &str) -> Result<&'a str> {
    v[k].as_str().filter(|s| id(s)).ok_or(BAD)
}
pub fn stamp(t: i64) -> String {
    DateTime::from_timestamp(t, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}
pub fn instant() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
#[derive(Clone)]
pub struct App {
    pub store: Arc<Store>,
    pub uploads: Arc<tokio::sync::Semaphore>,
    pub quota: i64,
    pub max_events: i64,
}
impl App {
    pub fn db(&self) -> &SqlitePool {
        &self.store.db
    }
    pub async fn auth(&self, token: &str, cookie: bool, session: &str) -> Result<Actor> {
        let sql = if cookie {
            "SELECT k.*,s.csrf FROM sessions s JOIN keys k ON k.digest=s.key_hash WHERE s.digest=? AND s.expires>unixepoch()"
        } else {
            "SELECT *,'' csrf FROM keys WHERE digest=?"
        };
        let r = q(sql)
            .bind(hash(token))
            .fetch_optional(self.db())
            .await?
            .ok_or(UNAUTH)?;
        let exp: i64 = r.get("expires");
        if r.get::<bool, _>("revoked") || exp != 0 && exp <= now() {
            return Err(UNAUTH);
        }
        if !matches!(r.get::<&str, _>("role"), "admin" | "ingest" | "publisher")
            && scalar::<_, bool>(
                "SELECT EXISTS(SELECT 1 FROM psina_retired WHERE digest=?) OR EXISTS(
                 SELECT 1 FROM psina_links WHERE project=? AND
                 (mode='managed' OR (mode='pilot' AND (actor=? OR (?='agent' AND actor=?)))))",
            )
            .bind(r.get::<&str, _>("digest"))
            .bind(r.get::<&str, _>("project"))
            .bind(r.get::<&str, _>("actor"))
            .bind(r.get::<&str, _>("role"))
            .bind(r.get::<&str, _>("owner"))
            .fetch_one(self.db())
            .await?
        {
            return Err(UNAUTH);
        }
        Ok(Actor {
            digest: r.get("digest"),
            propose: r.get("propose"),
            provider: r.get("provider"),
            telemetry: r.get("telemetry"),
            actor: r.get("actor"),
            role: r.get("role"),
            project: r.get("project"),
            owner: r.get("owner"),
            raw: r.get("raw"),
            csrf: r.get("csrf"),
            session: if cookie {
                hash(token)[..16].to_owned()
            } else {
                session.to_string()
            },
            request: uid(),
        })
    }
    pub async fn audit(&self, a: &Actor, action: &str, p: &str, subject: &str) -> Result<()> {
        q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,?,?,?,?,?)").bind(now()).bind(&a.actor).bind(action).bind(subject).bind(p).bind(&a.session).bind(&a.request).execute(self.db()).await?;
        Ok(())
    }
    pub async fn check(&self, a: &Actor, p: &str, scope: &str) -> Result<()> {
        if !id(p) || a.role != "admin" && a.project != p {
            return Err(MISSING);
        }
        let archived: bool = scalar("SELECT archived FROM projects WHERE id=?")
            .bind(p)
            .fetch_optional(self.db())
            .await?
            .ok_or(MISSING)?;
        if !a.allow(scope)
            || archived
                && matches!(
                    scope,
                    "write" | "feedback.submit" | "ingest" | "publish" | "agent.propose" | "ai.ask"
                )
        {
            return Err(DENY);
        }
        Ok(())
    }
    pub async fn issue_key(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        self.check(a, p, "admin").await?;
        let role = req(v, "role")?;
        let actor = req(v, "actor_id")?;
        if !matches!(
            role,
            "ingest"
                | "reader"
                | "tester"
                | "reviewer"
                | "operator"
                | "agent"
                | "publisher"
                | "maintainer"
        ) {
            return Err(BAD);
        }
        let propose = v["propose"] == true;
        let telemetry = v["trusted_sessions"] == true;
        let provider = v["provider"].as_str().unwrap_or("");
        if (propose || !provider.is_empty()) && role != "agent"
            || telemetry && role != "ingest"
            || !matches!(provider, "" | "local" | "external")
        {
            return Err(BAD);
        }
        let raw = v["raw"].as_bool().unwrap_or(false);
        if raw && !matches!(role, "reader" | "operator") {
            return Err(BAD);
        }
        let owner = if matches!(role, "agent" | "maintainer") {
            req(v, "owner")?
        } else {
            &a.actor
        };
        let exp = v["expires"].as_i64().unwrap_or(now() + 30 * 86400);
        if exp <= now() {
            return Err(BAD);
        }
        let token = format!("shn_{}{}", uid(), uid());
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        // A pre-existing free-form owner string must never become a grant on registration.
        if role == "maintainer"
            && v["rotate"] != true
            && q("SELECT 1 FROM keys WHERE project=? AND role='agent' AND owner=?")
                .bind(p)
                .bind(actor)
                .fetch_optional(&mut *tx)
                .await?
                .is_some()
        {
            return Err(Fault(409, "owner_in_use"));
        }
        if v["rotate"] == true {
            let existing = q("SELECT role,raw,owner FROM keys WHERE actor=? AND project=?")
                .bind(actor)
                .bind(p)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(MISSING)?;
            if existing.get::<&str, _>("role") != role
                || existing.get::<bool, _>("raw") != raw
                || existing.get::<&str, _>("owner") != owner
            {
                return Err(DENY);
            }
            q("DELETE FROM sessions WHERE key_hash=(SELECT digest FROM keys WHERE actor=?)")
                .bind(actor)
                .execute(&mut *tx)
                .await?;
            q("DELETE FROM keys WHERE actor=? AND project=?")
                .bind(actor)
                .bind(p)
                .execute(&mut *tx)
                .await?;
        }
        q("INSERT INTO keys(digest,actor,role,project,owner,raw,expires) VALUES(?,?,?,?,?,?,?)")
            .bind(hash(&token))
            .bind(actor)
            .bind(role)
            .bind(p)
            .bind(owner)
            .bind(raw)
            .bind(exp)
            .execute(&mut *tx)
            .await?;
        q("UPDATE keys SET propose=?,provider=?,telemetry=? WHERE actor=?")
            .bind(propose)
            .bind(provider)
            .bind(telemetry)
            .bind(actor)
            .execute(&mut *tx)
            .await?;
        q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,?,?,?,?,?)").bind(now()).bind(&a.actor).bind(if v["rotate"]==true{"rotate_key"}else{"issue_key"}).bind(actor).bind(p).bind(&a.session).bind(&a.request).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(json!({"actor_id":actor,"token":token,"expires":exp}))
    }
}
pub struct Actor {
    pub digest: String,
    pub propose: bool,
    pub provider: String,
    pub telemetry: bool,
    pub actor: String,
    pub role: String,
    pub project: String,
    pub owner: String,
    pub raw: bool,
    pub csrf: String,
    pub session: String,
    pub request: String,
}
impl Actor {
    pub fn allow(&self, s: &str) -> bool {
        match s {
            "agent.propose" => self.role == "agent" && self.propose,
            "ai.ask" => self.role == "agent" && !self.provider.is_empty(),
            "trusted_sessions" => self.role == "ingest" && self.telemetry,
            "admin" => self.role == "admin",
            "maintenance" => matches!(self.role.as_str(), "admin" | "maintainer"),
            "read" => matches!(
                self.role.as_str(),
                "admin" | "agent" | "operator" | "reader" | "tester" | "reviewer"
            ),
            "feedback.submit" => matches!(self.role.as_str(), "tester" | "operator" | "admin"),
            "feedback.image" => self.role == "reviewer",
            "write" => matches!(self.role.as_str(), "operator" | "admin"),
            "raw.read" => self.raw && matches!(self.role.as_str(), "reader" | "operator"),
            "publish" => self.role == "publisher",
            "ingest" => self.role == "ingest",
            _ => false,
        }
    }
    pub fn access(&self) -> V {
        let scopes: Vec<_> = [
            "read",
            "write",
            "raw.read",
            "feedback.submit",
            "feedback.image",
            "admin",
            "maintenance",
            "ingest",
            "publish",
            "agent.propose",
            "ai.ask",
            "trusted_sessions",
        ]
        .into_iter()
        .filter(|s| self.allow(s))
        .collect();
        json!({"schema_version":1,"actor_id":self.actor,"role":self.role,"project_id":self.project,"owner":self.owner,"scopes":scopes,"provider":self.provider,"csrf":self.csrf})
    }
}
