use axum::{
    Json,
    body::{Body, to_bytes},
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use shnir_ops::{Actor, App, BAD, DENY, Fault, MISSING, Result, UNAUTH, req};
use shnir_store::{hash, now, uid};
use sqlx::{Row, query as q};
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
include!(concat!(env!("OUT_DIR"), "/assets.rs"));

#[derive(Clone)]
pub struct Server {
    pub app: App,
    pub mcp_origins: std::sync::Arc<[String]>,
    pub ue_projects: std::sync::Arc<[String]>,
    pub limits: std::sync::Arc<tokio::sync::Mutex<BTreeMap<String, (f64, std::time::Instant)>>>,
}
fn header<'a>(h: &'a HeaderMap, name: &str) -> &'a str {
    h.get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}
fn answer(code: u16, v: V) -> Response {
    (StatusCode::from_u16(code).unwrap_or_default(), Json(v)).into_response()
}
fn cookie(mut response: Response, value: &str, age: u32) -> Response {
    response.headers_mut().insert(
        "set-cookie",
        format!("__Host-shnir={value}; Secure; HttpOnly; SameSite=Strict; Path=/; Max-Age={age}")
            .parse()
            .unwrap(),
    );
    response
}
pub async fn route(State(s): State<Server>, request: Request) -> Response {
    let mut res = match dispatch(&s, request).await {
        Ok(r) => r,
        Err(Fault(c, code)) => answer(
            c,
            json!({"schema_version":1,"request_id":uid(),"error":{"code":code,"message":code.replace('_'," "),"retryable":matches!(c,429|503|507)}}),
        ),
    };
    let status = res.status();
    let h = res.headers_mut();
    h.insert("cache-control", "no-store".parse().unwrap());
    h.insert("x-content-type-options", "nosniff".parse().unwrap());
    h.insert("content-security-policy","default-src 'self'; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'".parse().unwrap());
    if matches!(status.as_u16(), 429 | 503 | 507) {
        h.insert("retry-after", "5".parse().unwrap());
    }
    res
}
async fn parse(body: Body) -> Result<V> {
    let b = to_bytes(body, 262144)
        .await
        .map_err(|_| Fault(413, "too_large"))?;
    if b.is_empty() {
        return Ok(json!({}));
    }
    let v = shnir_protocol::parse(&b).map_err(|_| BAD)?;
    if !v.is_object() {
        return Err(BAD);
    }
    Ok(v)
}
async fn dispatch(s: &Server, r: Request) -> Result<Response> {
    let (parts, body) = r.into_parts();
    let h = &parts.headers;
    let path = parts.uri.path();
    let method = parts.method.as_str();
    let app = &s.app;
    if path == "/mcp" {
        return mcp(s, method, h, body).await;
    }
    if !path.starts_with("/api/v1/") {
        if method != "GET" {
            return Err(MISSING);
        }
        let (ty, bytes) = asset(if path == "/" { "/index.html" } else { path }).ok_or(MISSING)?;
        return Ok(([("content-type", ty)], bytes).into_response());
    }
    let route = path[8..].split('/').collect::<Vec<_>>();
    let segments = route.as_slice();
    if method == "GET" && matches!(segments, ["health", "live"] | ["health", "ready"]) {
        if segments[1] == "ready" {
            q("SELECT 1").execute(app.db()).await?;
            if !shnir_store::has_space(&app.store.root, 0).unwrap_or(false) {
                return Err(Fault(507, "storage_full"));
            }
        }
        return Ok(Json(json!({"ok":true})).into_response());
    }
    if method != "GET"
        && let Some(origin) = h.get("origin")
    {
        let host = parts
            .uri
            .authority()
            .map(|a| a.as_str())
            .unwrap_or(header(h, "host"));
        if origin != format!("https://{host}").as_str() {
            return Err(DENY);
        }
    }
    if let ["ue", p] = segments
        && method == "POST"
    {
        if !s.ue_projects.iter().any(|name| name == p) {
            return Err(MISSING);
        }
        if header(h, "content-type").split(';').next() != Some("application/octet-stream") {
            return Err(Fault(415, "unsupported_type"));
        }
        // Only a private forwarder can assert the trusted origin. Never infer it from XML.
        let sender = if h.contains_key("authorization") {
            let key = header(h, "authorization")
                .strip_prefix("Bearer ")
                .ok_or(UNAUTH)?;
            let actor = app.auth(key, false, "ue").await?;
            app.check(&actor, p, "ingest").await?;
            Some(actor)
        } else {
            None
        };
        return Ok(Json(crate::unreal::receive(s, p, body, sender).await?).into_response());
    }
    if method == "POST" && segments == ["session"] {
        let input = parse(body).await?;
        let token = input["token"].as_str().ok_or(UNAUTH)?;
        let a = app.auth(token, false, "login").await?;
        if !a.allow("read") || a.role == "agent" {
            return Err(DENY);
        }
        let sid = uid();
        let csrf = uid();
        q("INSERT INTO sessions(digest,key_hash,csrf,expires) VALUES(?,?,?,?)")
            .bind(hash(&sid))
            .bind(hash(token))
            .bind(&csrf)
            .bind(now() + 3600)
            .execute(app.db())
            .await?;
        return Ok(cookie(answer(200, json!({"csrf":csrf})), &sid, 3600));
    }
    let (key, cookie_auth) = if let Some(token) = header(h, "authorization").strip_prefix("Bearer ")
    {
        (token, false)
    } else {
        (
            header(h, "cookie")
                .split(';')
                .find_map(|s| s.trim().strip_prefix("__Host-shnir="))
                .ok_or(UNAUTH)?,
            true,
        )
    };
    let session = header(h, "x-shnir-session");
    let a = app
        .auth(
            key,
            cookie_auth,
            if shnir_protocol::id(session) {
                session
            } else {
                "cli"
            },
        )
        .await?;
    if h.contains_key("x-shnir-mcp") && a.role != "agent" {
        return Err(DENY);
    }
    if cookie_auth && method != "GET" && header(h, "x-csrf-token") != a.csrf {
        return Err(DENY);
    }
    if method == "DELETE" && segments == ["session"] {
        q("DELETE FROM sessions WHERE digest=?")
            .bind(hash(key))
            .execute(app.db())
            .await?;
        return Ok(cookie(answer(200, json!({"ok":true})), "", 0));
    }
    if let ["projects", p, "builds", b, "modules"] = segments
        && method == "POST"
    {
        app.check(&a, p, "publish").await?;
        let _slot = app
            .uploads
            .clone()
            .try_acquire_owned()
            .map_err(|_| Fault(429, "busy"))?;
        let size = header(h, "content-length")
            .parse::<u64>()
            .map_err(|_| BAD)?;
        if size == 0 || size > 1u64 << 32 {
            return Err(Fault(413, "too_large"));
        }
        if !shnir_store::has_space(&app.store.root, size).unwrap_or(false) {
            return Err(Fault(507, "storage_full"));
        }
        let tmp = app.store.root.join("staging").join(uid());
        let outcome = match tokio::time::timeout(
            Duration::from_secs(120),
            stream(body, &tmp, size, header(h, "x-content-sha256")),
        )
        .await
        {
            Ok(Ok(())) => {
                app.symbol(&a, p, b, &tmp, header(h, "x-content-sha256"))
                    .await
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err(Fault(408, "timeout")),
        };
        let _ = tokio::fs::remove_file(tmp).await;
        return Ok(Json(outcome?).into_response());
    }
    if let ["projects", p, "events", id, "attachments", fid] = segments {
        if method == "GET" {
            let file = app.download(&a, p, id, fid).await?;
            let file = tokio::fs::File::open(file).await.map_err(|_| MISSING)?;
            let body = Body::from_stream(tokio_util::io::ReaderStream::new(file));
            return Ok((
                [
                    ("content-type", "application/octet-stream"),
                    ("content-disposition", "attachment"),
                ],
                body,
            )
                .into_response());
        }
        if method == "PUT" {
            app.check(
                &a,
                p,
                if a.role == "publisher" {
                    "publish"
                } else {
                    "ingest"
                },
            )
            .await?;
            let trust: String =
                sqlx::query_scalar("SELECT trust FROM events WHERE project=? AND id=?")
                    .bind(p)
                    .bind(id)
                    .fetch_optional(app.db())
                    .await?
                    .ok_or(MISSING)?;
            app.check(
                &a,
                p,
                if trust == "trusted" {
                    "publish"
                } else {
                    "ingest"
                },
            )
            .await?;
            let _slot = app
                .uploads
                .clone()
                .try_acquire_owned()
                .map_err(|_| Fault(429, "busy"))?;
            let (size, expected) = app.file_meta(p, id, fid).await?;
            if header(h, "content-length").parse::<u64>().ok() != Some(size) {
                return Err(BAD);
            }
            let tmp = app.store.root.join("staging").join(uid());
            let result = tokio::time::timeout(
                Duration::from_secs(120),
                stream(body, &tmp, size, &expected),
            )
            .await;
            let status = match result {
                Ok(Ok(())) => app.put(p, id, fid, &tmp).await,
                Ok(Err(e)) => Err(e),
                Err(_) => Err(Fault(408, "timeout")),
            };
            let _ = tokio::fs::remove_file(tmp).await;
            return Ok(answer(status?, json!({"state":"available"})));
        }
    }
    let mut v = if method == "GET" {
        let mut v = json!({});
        for (k, value) in url::form_urlencoded::parse(parts.uri.query().unwrap_or("").as_bytes()) {
            if !value.is_empty() {
                v[k.as_ref()] = if k == "limit" {
                    json!(value.parse::<u32>().map_err(|_| BAD)?)
                } else {
                    json!(value)
                }
            }
        }
        v
    } else {
        parse(body).await?
    };
    if let ["projects", p, ..] = segments {
        if v.get("project_id").is_some_and(|x| x != p) {
            return Err(BAD);
        }
        v["project_id"] = json!(p);
    }
    let value = match (method, segments) {
        ("GET", ["projects", p, "feedback"]) => app.feedback_list(&a, p).await?,
        ("POST", ["projects", p, "feedback"]) => app.submit_feedback(&a, p, &v).await?,
        ("DELETE", ["projects", p, "feedback", id]) => app.delete_feedback(&a, p, id).await?,
        ("POST", ["projects", p, "builds"]) => app.register(&a, p, v).await?,
        ("POST", ["projects", p, "channels"]) => app.channel(&a, p, &v).await?,
        ("POST", ["projects", p, "imports", "smelter"]) => {
            let (code, out) = app.import_report(&a, p, v).await?;
            return Ok(answer(code, out));
        }
        ("GET", ["projects", _, "builds", b]) => {
            v["build_id"] = json!(b);
            app.op(&a, "get_build", v).await?
        }
        ("GET", ["projects", _, "events", e, "stacktrace"]) => {
            v["event_id"] = json!(e);
            app.op(&a, "get_stacktrace", v).await?
        }
        ("GET", ["access"]) => a.access(),
        ("GET", ["capabilities"]) => app.op(&a, "capabilities", v).await?,
        ("GET", ["projects"]) => app.op(&a, "list_projects", v).await?,
        ("POST", ["projects"]) if a.allow("admin") => {
            let p = req(&v, "project_id")?;
            let name = v["name"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 150)
                .ok_or(BAD)?;
            q("INSERT INTO projects(id,name) VALUES(?,?)")
                .bind(p)
                .bind(name)
                .execute(app.db())
                .await?;
            app.audit(&a, "create", p, p).await?;
            json!({"project_id":p,"name":name,"archived":false})
        }
        ("PATCH", ["projects", p]) if a.allow("admin") => {
            let archived = v["archived"].as_bool().ok_or(BAD)?;
            if q("UPDATE projects SET archived=? WHERE id=?")
                .bind(archived)
                .bind(p)
                .execute(app.db())
                .await?
                .rows_affected()
                == 0
            {
                return Err(MISSING);
            }
            app.audit(&a, "archive", p, p).await?;
            json!({"archived":archived})
        }
        ("POST", ["projects", p, "credentials"]) => app.issue_key(&a, p, &v).await?,
        ("GET", ["projects", p, "maintenance"]) => app.maintenance(&a, p).await?,
        ("POST", ["projects", p, "maintenance"]) => app.maintain_agent(&a, p, &v).await?,
        ("DELETE", ["projects", p, "credentials", actor]) if a.allow("admin") => {
            if q("UPDATE keys SET revoked=1 WHERE project=? AND actor=? AND role!='admin'")
                .bind(p)
                .bind(actor)
                .execute(app.db())
                .await?
                .rows_affected()
                == 0
            {
                return Err(MISSING);
            }
            app.audit(&a, "revoke", p, actor).await?;
            json!({"revoked":true})
        }
        ("POST", ["projects", p, "potask"]) => app.potask(&a, p, &v).await?,
        ("POST", ["projects", p, "review"]) => app.review(&a, p, &v).await?,
        ("POST", ["projects", p, "changes"]) => app.publish_changes(&a, p, &v).await?,
        ("POST", ["projects", p, "links"]) => app.link_task(&a, p, &v).await?,
        ("POST", ["projects", p, "probe"]) => {
            app.check(&a, p, "ingest").await?;
            if v["schema_version"] != 1 || v["kind"] != "diagnostic" {
                return Err(BAD);
            }
            json!({"schema_version":1,"project_id":p,"accepted":true,"stored":false})
        }
        ("POST", ["projects", p, "events"]) => {
            if !a.allow("ingest") {
                return Err(DENY);
            }
            let mut map = s.limits.lock().await;
            let (tokens, last) = map
                .entry(a.actor.clone())
                .or_insert((60., std::time::Instant::now()));
            *tokens = (*tokens + last.elapsed().as_secs_f64() * 30.).min(60.);
            *last = std::time::Instant::now();
            if *tokens < 1. {
                drop(map);
                if a.project == *p {
                    app.rejected(p, "rate_limited").await;
                }
                return Err(Fault(429, "rate_limited"));
            }
            *tokens -= 1.;
            drop(map);
            let (code, result) = app.receive(&a, p, v).await?;
            return Ok(answer(code, result));
        }
        ("POST", ["projects", p, "events", e, "reprocess"]) => {
            app.check(&a, p, "write").await?;
            if q("INSERT INTO jobs(project,id) SELECT project,id FROM events WHERE project=? AND id=? AND payload IS NOT NULL AND json_valid(payload) AND json_extract(payload,'$.kind') NOT IN ('session_start','session_end','performance','feedback') AND NOT (json_extract(payload,'$.kind')='recovered' AND json_type(payload,'$.episode_id') IS NOT NULL) ON CONFLICT(project,id) DO NOTHING").bind(p).bind(e).execute(app.db()).await?.rows_affected()==0{return Err(Fault(409,"not_reprocessable"))}
            app.audit(&a, "reprocess", p, e).await?;
            json!({"queued":true})
        }
        ("GET", ["projects", _, "issues"]) => app.op(&a, "list_issues", v).await?,
        ("GET", ["projects", _, "issues", i]) => {
            v["issue_id"] = json!(i);
            app.op(&a, "get_issue", v).await?
        }
        ("GET", ["projects", _, "events", e]) => {
            v["event_id"] = json!(e);
            app.op(&a, "get_event", v).await?
        }
        ("PATCH", ["projects", p, "issues", i]) => {
            app.change(
                &a,
                p,
                i,
                header(h, "if-match")
                    .trim_matches('"')
                    .parse()
                    .map_err(|_| BAD)?,
                &v,
            )
            .await?
        }
        ("POST", ["projects", _, "operations", name]) => app.op(&a, name, v).await?,
        ("POST", ["operations", name]) => app.op(&a, name, v).await?,
        ("GET", ["storage"]) => app.storage(&a).await?,
        ("POST", ["cleanup"]) if a.allow("admin") => {
            app.cleanup(now(), v["dry_run"].as_bool().unwrap_or(true))
                .await?
        }
        ("GET", ["projects", p, "stats"]) => stats(app, &a, p).await?,
        _ => return Err(if a.role == "admin" { MISSING } else { DENY }),
    };
    Ok(Json(value).into_response())
}
async fn stream(body: Body, path: &std::path::Path, size: u64, expected: &str) -> Result<()> {
    use futures_util::StreamExt;
    let mut file = tokio::fs::File::create_new(path).await?;
    let mut h = Sha256::new();
    let mut n = 0;
    let mut src = body.into_data_stream();
    while let Some(chunk) = src.next().await {
        let b = chunk.map_err(|_| BAD)?;
        n += b.len() as u64;
        if n > size {
            return Err(BAD);
        }
        h.update(&b);
        file.write_all(&b).await?;
    }
    file.sync_all().await?;
    if n != size || format!("{:x}", h.finalize()) != expected {
        return Err(Fault(422, "hash_mismatch"));
    }
    Ok(())
}
async fn stats(app: &App, a: &Actor, p: &str) -> Result<V> {
    app.check(a, p, "read").await?;
    let mut out = json!({});
    for r in q("SELECT * FROM counters WHERE project=?")
        .bind(p)
        .fetch_all(app.db())
        .await?
    {
        out[r.get::<&str, _>("metric")] = json!(r.get::<i64, _>("total"));
    }
    out["jobs"] = json!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs WHERE project=?")
            .bind(p)
            .fetch_one(app.db())
            .await?
    );
    Ok(out)
}

// Streamable HTTP, JSON responses only. GET/SSE is deliberately unsupported.
async fn mcp(s: &Server, method: &str, h: &HeaderMap, body: Body) -> Result<Response> {
    if s.mcp_origins.is_empty() {
        return Err(MISSING);
    }
    if h.contains_key("origin")
        && (h.get_all("origin").iter().count() != 1
            || !s.mcp_origins.iter().any(|o| o == header(h, "origin")))
    {
        return Err(DENY);
    }
    let key = header(h, "authorization")
        .strip_prefix("Bearer ")
        .ok_or(UNAUTH)?;
    let sid = header(h, "mcp-session-id");
    let mut actor = s.app.auth(key, false, "https").await?;
    if actor.role != "agent" {
        return Err(DENY);
    }
    if method != "POST" && method != "DELETE" {
        return Err(Fault(405, "method_not_allowed"));
    }
    let r = if method == "POST" {
        if header(h, "content-type").split(';').next() != Some("application/json") {
            return Err(Fault(415, "unsupported_type"));
        }
        let accept = header(h, "accept");
        if !accept.contains("application/json") || !accept.contains("text/event-stream") {
            return Err(Fault(406, "unsupported_response"));
        }
        parse(body).await?
    } else {
        V::Null
    };
    let init = r["method"] == "initialize";
    let session = if init {
        if !sid.is_empty() || r.get("id").is_none() || r["jsonrpc"] != "2.0" {
            return Err(BAD);
        }
        let id = uid();
        q("DELETE FROM mcp_sessions WHERE expires<=?")
            .bind(now())
            .execute(s.app.db())
            .await?;
        q("INSERT INTO mcp_sessions VALUES(?,?,?)")
            .bind(hash(&id))
            .bind(&actor.digest)
            .bind(now() + 3600)
            .execute(s.app.db())
            .await?;
        id
    } else {
        if sid.is_empty() {
            return Err(BAD);
        }
        if header(h, "mcp-protocol-version") != "2025-11-25" {
            return Err(Fault(400, "unsupported_version"));
        }
        if q("SELECT 1 FROM mcp_sessions WHERE id=? AND digest=? AND expires>?")
            .bind(hash(sid))
            .bind(&actor.digest)
            .bind(now())
            .fetch_optional(s.app.db())
            .await?
            .is_none()
        {
            return Err(MISSING);
        }
        sid.to_owned()
    };
    if method == "DELETE" {
        q("DELETE FROM mcp_sessions WHERE id=?")
            .bind(hash(&session))
            .execute(s.app.db())
            .await?;
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    if r["jsonrpc"] != "2.0" {
        return Err(BAD);
    }
    actor.session = hash(&session)[..16].to_owned();
    let mut initialized = !init;
    let answer = shnir_mcp::handle(r, &mut initialized, |name, args| async move {
        Ok(s.app
            .op(&actor, &name, args)
            .await
            .unwrap_or_else(|e| json!({"error":{"code":e.1}})))
    })
    .await;
    let mut response = match answer {
        Some(v) => Json(v).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    };
    if init {
        response
            .headers_mut()
            .insert("mcp-session-id", session.parse().map_err(|_| BAD)?);
    }
    Ok(response)
}
