//! UE 5.8.4 DataRouter. Never store query parameters, report paths, XML, logs or comments.
use crate::http::Server;
use axum::body::{Body, to_bytes};
use flate2::{Decompress, FlushDecompress, Status};
use roxmltree::{Document, Node, ParsingOptions};
use serde_json::{Value as V, json};
use shnir_ops::{Actor, Fault, Result, stamp};
use shnir_store::{hash, now, uid};
use std::time::{Duration, Instant};
const MAX: usize = 80 << 20;
const LARGE: Fault = Fault(413, "too_large");
const INVALID: Fault = Fault(422, "invalid_ue_report");

fn inflate(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut dec = Decompress::new(true);
    let mut out = Vec::new();
    let mut page = [0u8; 65536];
    loop {
        let at = dec.total_in() as usize;
        let size = dec.total_out() as usize;
        let state = dec
            .decompress(&bytes[at..], &mut page, FlushDecompress::None)
            .map_err(|_| INVALID)?;
        let end = dec.total_out() as usize;
        if end > MAX {
            return Err(LARGE);
        }
        out.extend_from_slice(&page[..end - size]);
        if state == Status::StreamEnd {
            return if dec.total_in() as usize == bytes.len() {
                Ok(out)
            } else {
                Err(INVALID)
            };
        }
        if end == size && dec.total_in() as usize == at {
            return Err(INVALID);
        }
    }
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (part, rest) = self.0.split_at_checked(n).ok_or(INVALID)?;
        self.0 = rest;
        Ok(part)
    }
    fn number(&mut self) -> Result<usize> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().map_err(|_| INVALID)?) as usize)
    }
    fn name(&mut self) -> Result<&'a str> {
        if self.number()? != 260 {
            return Err(INVALID);
        }
        let raw = self.take(260)?;
        let end = raw.iter().position(|&b| b == 0).ok_or(INVALID)?;
        let text = std::str::from_utf8(&raw[..end]).map_err(|_| INVALID)?;
        if !shnir_protocol::id(text) || raw[end..].iter().any(|b| *b != 0) {
            return Err(INVALID);
        }
        Ok(text)
    }
}
fn field<'a>(node: Node<'a, '_>, name: &str) -> Result<Option<&'a str>> {
    let mut values = node.children().filter(|n| n.has_tag_name(name));
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() || value.children().any(|n| n.is_element()) {
        return Err(INVALID);
    }
    Ok(value.text().map(str::trim))
}
fn context(xml: &[u8], dir: &str) -> Result<V> {
    let xml = std::str::from_utf8(xml).map_err(|_| INVALID)?;
    let doc = Document::parse_with_options(
        xml,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 20000,
            ..Default::default()
        },
    )
    .map_err(|_| INVALID)?;
    let root = doc.root_element();
    if !root.has_tag_name("FGenericCrashContext") {
        return Err(INVALID);
    }
    let mut runtime = root
        .children()
        .filter(|n| n.has_tag_name("RuntimeProperties"));
    let props = runtime.next().ok_or(INVALID)?;
    if runtime.next().is_some() || field(props, "CrashGUID")? != Some(dir) {
        return Err(INVALID);
    }
    let id = dir
        .strip_prefix("UECC-Windows-")
        .and_then(|s| s.split_once('_'))
        .ok_or(INVALID)?;
    if id.0.len() != 32
        || !id.0.bytes().all(|c| c.is_ascii_hexdigit())
        || id.1.len() != 4
        || !id.1.bytes().all(|c| c.is_ascii_digit())
    {
        return Err(INVALID);
    }
    let ty = field(props, "CrashType")?.ok_or(INVALID)?;
    let (kind, level) = match ty {
        "Ensure" => ("ensure", "warning"),
        "Assert" => ("assert", "error"),
        "Crash" => ("crash", "fatal"),
        _ => return Err(Fault(422, "unsupported_ue_type")),
    };
    for (k, expected) in [("IsEnsure", ty == "Ensure"), ("IsAssert", ty == "Assert")] {
        if let Some(value) = field(props, k)?
            && !value.eq_ignore_ascii_case(if expected { "true" } else { "false" })
        {
            return Err(INVALID);
        }
    }
    let version = field(props, "EngineVersion")?.unwrap_or("unknown");
    let known = version == "5.8.4-58902052+++UE5+Release-5.8";
    let version = if known { version } else { "unknown" };
    let mut event = json!({"schema_version":1,"event_id":format!("ue-{dir}"),"kind":kind,"severity":level,"component":"unreal","environment":"game","exception":{"type":format!("UE{ty}")},"tags":{"ue_version":version,"ue_compatibility":if known{"recognized"}else{"unknown"}}});
    if let Some(game) = root.children().find(|n| n.has_tag_name("GameData")) {
        for (key, xml) in [
            ("map", "ShnirMap"),
            ("gpu", "ShnirGame_gpu"),
            ("rhi", "ShnirGame_rhi"),
            ("driver", "ShnirGame_driver"),
            ("content", "ShnirGame_content"),
            ("ram", "ShnirGame_ram"),
        ] {
            if let Some(value) = field(game, xml)?.filter(|s| !s.is_empty()) {
                let label = shnir_core::game_value(key, value).ok_or(INVALID)?;
                event["game"][key] = json!(label);
                if key == "map" {
                    event["tags"]["ue_map"] = json!(label);
                }
            }
        }
        if let Some(b) = field(game, "ShnirBuildId")?.filter(|s| shnir_protocol::id(s)) {
            event["build_id"] = json!(b);
            if let Some(sid) = field(game, "ShnirSessionId")?
                .filter(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            {
                event["session_id"] = json!(sid);
                if let Some(channel) =
                    field(game, "ShnirChannel")?.filter(|s| shnir_protocol::id(s))
                {
                    event["channel"] = json!(channel);
                }
            }
        }
    }
    if let Some(time) = field(props, "TimeOfCrash")?
        .and_then(|s| s.parse::<i64>().ok())
        .map(|ticks| ticks / 10_000_000 - 62_135_596_800)
        .filter(|s| *s > 946684800 && *s <= now() + 300)
    {
        event["occurred_at"] = json!(stamp(time))
    }
    Ok(event)
}
struct Report {
    event: V,
    dump: Option<Vec<u8>>,
}
fn parse(bytes: &[u8]) -> Result<Report> {
    let data = inflate(bytes)?;
    let mut r = Reader(&data);
    if r.take(3)? != b"CR1" {
        return Err(Fault(422, "unsupported_ue_format"));
    }
    let dir = r.name()?;
    if r.name()? != format!("{dir}.uecrash") || r.number()? != data.len() {
        return Err(INVALID);
    }
    let count = r.number()?;
    if count > 16 {
        return Err(LARGE);
    }
    let mut event = None;
    let mut dump = None;
    // Only retain the last 24 severity labels. Never retain client-supplied log text.
    let mut levels = std::collections::VecDeque::with_capacity(24);
    let mut names = std::collections::HashSet::new();
    for index in 0..count {
        if r.number()? != index {
            return Err(INVALID);
        }
        let name = r.name()?.to_ascii_lowercase();
        if !names.insert(name.clone()) {
            return Err(INVALID);
        }
        let size = r.number()?;
        let file = r.take(size)?;
        if name == "crashcontext.runtime-xml" {
            if size > 2 << 20 {
                return Err(LARGE);
            }
            event = Some(context(file, dir)?);
        } else if name.ends_with(".log") && size <= 2 << 20 {
            if let Ok(log) = std::str::from_utf8(file) {
                for line in log.lines() {
                    let levels_allowed = [
                        (": Fatal: ", "Fatal"),
                        (": Error: ", "Error"),
                        (": Warning: ", "Warning"),
                    ];
                    if let Some((_, level)) = levels_allowed
                        .into_iter()
                        .find(|(pattern, _)| line.contains(pattern))
                    {
                        if levels.len() == 24 {
                            levels.pop_front();
                        }
                        levels.push_back(level);
                    }
                }
            }
        } else if name.ends_with(".dmp") {
            if size > 64 << 20 {
                return Err(LARGE);
            }
            if dump.is_some() || !file.starts_with(b"MDMP") {
                return Err(INVALID);
            }
            dump = Some(file.to_owned());
        }
    }
    if !r.0.is_empty() {
        return Err(INVALID);
    }
    let mut event = event.ok_or(INVALID)?;
    if !levels.is_empty() {
        event["tags"]["ue_log_levels"] = json!(levels.make_contiguous().join(","));
    }
    if let Some(file) = &dump {
        event["attachments"] =
            json!([{"kind":"minidump","file_id":"dump","size":file.len(),"sha256":hash(file)}])
    }
    Ok(Report { event, dump })
}
pub async fn receive(server: &Server, p: &str, body: Body, sender: Option<Actor>) -> Result<V> {
    let app = &server.app;
    let actor = Actor {
        digest: String::new(),
        propose: false,
        provider: String::new(),
        telemetry: sender.as_ref().is_some_and(|s| s.allow("trusted_sessions")),
        actor: format!("ue:{p}"),
        role: "ingest".into(),
        project: p.into(),
        raw: false,
        owner: String::new(),
        csrf: String::new(),
        session: "ue".into(),
        request: uid(),
    };
    app.check(&actor, p, "ingest").await?;
    {
        let mut map = server.limits.lock().await;
        let (tokens, last) = map
            .entry(actor.actor.clone())
            .or_insert((10., Instant::now()));
        *tokens = (*tokens + last.elapsed().as_secs_f64() * 2.).min(10.);
        *last = Instant::now();
        if *tokens < 1. {
            return Err(Fault(429, "rate_limited"));
        }
        *tokens -= 1.;
    }
    let permit = app
        .uploads
        .clone()
        .try_acquire_owned()
        .map_err(|_| Fault(429, "busy"))?;
    let data = tokio::time::timeout(Duration::from_secs(90), to_bytes(body, MAX))
        .await
        .map_err(|_| Fault(408, "timeout"))?
        .map_err(|_| LARGE)?;
    let (report, _permit) = tokio::task::spawn_blocking(move || (parse(&data), permit))
        .await
        .map_err(|_| INVALID)?;
    let Report { mut event, dump } = report?;
    let id = event["event_id"].as_str().ok_or(INVALID)?.to_string();
    if event["occurred_at"].is_null() {
        let old: Option<String> =
            sqlx::query_scalar("SELECT occurred FROM events WHERE project=? AND id=?")
                .bind(p)
                .bind(&id)
                .fetch_optional(app.db())
                .await?;
        event["occurred_at"] = json!(old.unwrap_or_else(|| stamp(now())));
    }
    if let Some(key) = sender.as_ref() {
        app.live(key).await?;
    }
    let (_, receipt) = app.receive(&actor, p, event).await?;
    if let Some(bytes) = dump
        && receipt["pending_files"]
            .as_array()
            .is_some_and(|s| !s.is_empty())
    {
        app.file_meta(p, &id, "dump").await?;
        let tmp = app.store.root.join("staging").join(uid());
        let outcome = async {
            use tokio::io::AsyncWriteExt;
            let mut f = tokio::fs::File::create_new(&tmp).await?;
            f.write_all(&bytes).await?;
            f.sync_all().await?;
            drop(f);
            app.put(p, &id, "dump", &tmp).await
        }
        .await;
        let _ = tokio::fs::remove_file(tmp).await;
        outcome?;
    }
    Ok(json!({"schema_version":1,"event_id":id,"receipt_id":receipt["receipt_id"]}))
}
