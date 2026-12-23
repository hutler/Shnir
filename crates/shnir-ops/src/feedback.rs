use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use shnir_store::{has_space, secret_file};

// Only bounded RGB pixels cross the wire. Never decode a user-supplied image container here.
fn screenshot(v: &V) -> Result<Option<Vec<u8>>> {
    let Some(img) = v.get("screenshot") else {
        return Ok(None);
    };
    if v["screenshot_consent"] != true {
        return Err(BAD);
    }
    let w = img["width"]
        .as_u64()
        .filter(|x| (1..=320).contains(x))
        .ok_or(BAD)?;
    let h = img["height"]
        .as_u64()
        .filter(|x| (1..=180).contains(x))
        .ok_or(BAD)?;
    let pixels = STANDARD
        .decode(img["rgb"].as_str().ok_or(BAD)?)
        .map_err(|_| BAD)?;
    if pixels.len() != (w * h * 3) as usize {
        return Err(BAD);
    }
    let mut buf = Vec::new();
    let mut encoder = png::Encoder::new(&mut buf, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().map_err(|_| BAD)?;
    writer.write_image_data(&pixels).map_err(|_| BAD)?;
    writer.finish().map_err(|_| BAD)?;
    Ok(Some(buf))
}
impl App {
    pub async fn submit_feedback(&self, a: &Actor, p: &str, v: &V) -> Result<V> {
        self.check(a, p, "feedback.submit").await?;
        let session = req(v, "session_id")?;
        let id = format!("fb-{}", req(v, "submission_id")?);
        let message = v["message"].as_str().ok_or(BAD)?.trim();
        if !shnir_protocol::id(&id)
            || v["consent"] != true
            || message.is_empty()
            || message.chars().count() > 2000
        {
            return Err(BAD);
        }
        let image = screenshot(v)?;
        let checksum =
            hash(json!([a.actor, session, message, image.as_ref().map(hash)]).to_string());
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        if let Some(old) = q("SELECT checksum,state FROM events WHERE project=? AND id=?")
            .bind(p)
            .bind(&id)
            .fetch_optional(&mut *tx)
            .await?
        {
            if old.get::<&str, _>("state") == "expired"
                || old.get::<&str, _>("checksum") != checksum
            {
                return Err(Fault(409, "submission_conflict"));
            }
            return Ok(json!({"event_id":id}));
        }
        let time = now();
        let session_row=q("SELECT json_extract(payload,'$.environment') env,json_extract(payload,'$.build_id') build FROM events WHERE project=? AND accepted>? AND json_valid(payload) AND json_extract(payload,'$.kind')='session_start' AND json_extract(payload,'$.session_id')=? ORDER BY trust='trusted' DESC,accepted DESC,id LIMIT 1").bind(p).bind(time-2592000).bind(session).fetch_optional(&mut *tx).await?.ok_or(MISSING)?;
        let n: i64 = scalar("SELECT count(*) FROM events WHERE project=? AND payload IS NOT NULL")
            .bind(p)
            .fetch_one(&mut *tx)
            .await?;
        if n >= self.max_events {
            return Err(Fault(429, "project_quota"));
        }
        if !has_space(
            &self.store.root,
            image.as_ref().map_or(0, |x| x.len() as u64),
        )
        .unwrap_or(false)
        {
            return Err(Fault(507, "storage_full"));
        }
        let data = json!({"schema_version":1,"event_id":id,"kind":"feedback","session_id":session,"build_id":session_row.get::<&str,_>("build"),"message":shnir_core::scrub(message),"severity":"info","occurred_at":stamp(time),"environment":session_row.get::<Option<&str>,_>("env").unwrap_or("unknown")});
        q("INSERT INTO events(project,id,receipt,checksum,accepted,occurred,payload,state,trust) VALUES(?,?,?,?,?,?,?,'complete','client')").bind(p).bind(&id).bind(&a.request).bind(checksum).bind(time).bind(stamp(time)).bind(data.to_string()).execute(&mut *tx).await?;
        q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,'feedback_submit',?,?,?,?)").bind(time).bind(&a.actor).bind(&id).bind(p).bind(&a.session).bind(&a.request).execute(&mut *tx).await?;
        if let Some(buf) = image {
            let taken: i64 = scalar(
                "SELECT coalesce(sum(size),0) FROM files WHERE project=? AND state='available'",
            )
            .bind(p)
            .fetch_one(&mut *tx)
            .await?;
            if taken + buf.len() as i64 > self.quota {
                return Err(Fault(507, "project_quota"));
            }
            let name = uid();
            q("INSERT INTO files(project,id,fid,kind,sha,size,state,path) VALUES(?,?,'preview','screenshot',?,?,'available',?)").bind(p).bind(&id).bind(hash(&buf)).bind(buf.len() as i64).bind(&name).execute(&mut *tx).await?;
            secret_file(&self.store.root.join("blobs").join(name), &buf)
                .map_err(|_| Fault(507, "storage_full"))?;
        }
        tx.commit().await?;
        Ok(json!({"event_id":id}))
    }
    pub async fn feedback_list(&self, a: &Actor, p: &str) -> Result<V> {
        self.check(a, p, "read").await?;
        if a.role == "agent" {
            return Err(DENY);
        }
        let rows=q("SELECT e.id,e.payload,e.accepted,f.state,au.actor FROM events e JOIN audit au ON au.project=e.project AND au.subject=e.id AND au.request=e.receipt AND au.action='feedback_submit' LEFT JOIN files f ON f.project=e.project AND f.id=e.id AND f.fid='preview' WHERE e.project=? AND e.id GLOB 'fb-*' AND e.payload IS NOT NULL AND e.accepted>unixepoch()-2592000 ORDER BY e.accepted DESC,e.rowid DESC LIMIT 100").bind(p).fetch_all(self.db()).await?;
        let mut items = Vec::new();
        for r in rows {
            let data: V = serde_json::from_str(r.get("payload")).map_err(|_| BAD)?;
            let state = r.get::<Option<&str>, _>("state");
            let image = match state {
                Some("available") if r.get::<i64, _>("accepted") > now() - 604800 => {
                    if a.allow("feedback.image") {
                        "available"
                    } else {
                        "restricted"
                    }
                }
                Some(_) => "expired",
                None => "none",
            };
            items.push(json!({"event_id":r.get::<&str,_>("id"),"session_id":data["session_id"],"build_id":data["build_id"],"message":data["message"],"occurred_at":data["occurred_at"],"screenshot":image,"can_delete":a.allow("write") || (a.role=="tester" && r.get::<&str,_>("actor")==a.actor)}))
        }
        Ok(json!({"items":items}))
    }
    pub async fn delete_feedback(&self, a: &Actor, p: &str, id: &str) -> Result<V> {
        self.check(a, p, "feedback.submit").await?;
        let _guard = shnir_store::retention_lock(&self.store.root)
            .map_err(|_| Fault(503, "retention_unavailable"))?;
        let mut tx = self.db().begin_with("BEGIN IMMEDIATE").await?;
        let row=q("SELECT f.path,au.actor FROM events e JOIN audit au ON au.project=e.project AND au.subject=e.id AND au.request=e.receipt AND au.action='feedback_submit' LEFT JOIN files f ON f.project=e.project AND f.id=e.id AND f.fid='preview' WHERE e.project=? AND e.id=? AND e.payload IS NOT NULL AND json_extract(e.payload,'$.kind')='feedback'").bind(p).bind(id).fetch_optional(&mut *tx).await?.ok_or(MISSING)?;
        if !a.allow("write") && row.get::<&str, _>("actor") != a.actor {
            return Err(DENY);
        }
        q("UPDATE events SET payload=NULL,state='expired' WHERE project=? AND id=?")
            .bind(p)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        q("UPDATE files SET path=NULL,state='expired' WHERE project=? AND id=?")
            .bind(p)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        q("INSERT INTO audit(at,actor,action,subject,project,session,request) VALUES(?,?,'feedback_delete',?,?,?,?)").bind(now()).bind(&a.actor).bind(id).bind(p).bind(&a.session).bind(&a.request).execute(&mut *tx).await?;
        tx.commit().await?;
        if let Some(name) = row.get::<Option<String>, _>("path") {
            let _ = tokio::fs::remove_file(self.store.root.join("blobs").join(name)).await;
        }
        Ok(json!({"deleted":true}))
    }
}
