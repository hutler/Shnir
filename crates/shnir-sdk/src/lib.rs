//! Local-only SDK. Only the external reporter knows the server or credentials.
mod ffi;
mod monitor;
use anyhow::{Context, Result, bail, ensure};
use chrono::{SecondsFormat, Utc};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;
const MAX_RECORD: usize = 96 * 1024;
const MAX_COUNT: usize = 1000;
const WEEK: i64 = 604800;
pub fn now() -> i64 {
    Utc::now().timestamp_millis()
}
fn stamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}
fn digest(b: &[u8]) -> String {
    format!("{:x}", Sha256::digest(b))
}
fn uid() -> String {
    Uuid::new_v4().simple().to_string()
}
fn id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && !matches!(s, "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && shnir_core::scrub(s) == s
}
fn regular(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_file())
}
fn open(p: &Path, exclusive: bool) -> Result<File> {
    if let Ok(m) = p.symlink_metadata() {
        ensure!(m.is_file(), "invalid_path")
    }
    let mut opts = OpenOptions::new();
    opts.read(true)
        .write(true)
        .create(true)
        .create_new(exclusive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    Ok(opts.open(p)?)
}
fn save(p: &Path, data: &[u8]) -> Result<()> {
    let tmp = p.with_extension("tmp");
    let mut f = open(&tmp, true)?;
    let result = (|| -> Result<()> {
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, p)?;
        #[cfg(unix)]
        File::open(p.parent().unwrap())?.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
fn read(p: &Path) -> Result<V> {
    let m = p.symlink_metadata()?;
    ensure!(
        m.is_file() && m.len() <= MAX_RECORD as u64,
        "invalid_record"
    );
    Ok(serde_json::from_slice(&fs::read(p)?)?)
}
fn remove(p: &Path) -> Result<()> {
    match fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
#[derive(Clone)]
pub struct Queue {
    dir: PathBuf,
    project: String,
}
impl Queue {
    pub fn at(root: &Path, project: &str) -> Result<Self> {
        ensure!(id(project), "invalid_project");
        Ok(Self {
            dir: root.join(format!("shnir-{}", digest(project.as_bytes()))),
            project: project.into(),
        })
    }
    fn guard(&self) -> Result<File> {
        ensure!(self.dir.symlink_metadata()?.is_dir(), "unsafe_queue");
        let f = open(&self.dir.join("writer.lock"), false)?;
        if std::thread::panicking() {
            f.try_lock()?
        } else {
            f.lock()?
        }
        for entry in fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "tmp") {
                remove(&path)?
            }
        }
        Ok(f)
    }
    pub fn sender(&self) -> Result<Option<File>> {
        ensure!(self.dir.symlink_metadata()?.is_dir(), "unsafe_queue");
        let f = open(&self.dir.join("sender.lock"), false)?;
        match f.try_lock() {
            Ok(()) => Ok(Some(f)),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let p = entry?.path();
            if p.extension().is_some_and(|e| e == "event" || e == "bad") {
                files.push(p)
            }
        }
        files.sort();
        Ok(files)
    }
    fn epoch(&self) -> Result<String> {
        let f = self.dir.join("consent");
        ensure!(regular(&f), "consent_denied");
        let v = read(&f)?;
        ensure!(v["project"] == self.project, "project_mismatch");
        Ok(v["epoch"]
            .as_str()
            .filter(|s| s.len() == 32)
            .ok_or_else(|| anyhow::anyhow!("consent_denied"))?
            .to_owned())
    }
    pub fn status(&self) -> Result<V> {
        ensure!(self.dir.symlink_metadata()?.is_dir(), "queue_missing");
        let files = self.files()?;
        let bad = files
            .iter()
            .filter(|x| x.extension().unwrap() == "bad")
            .count();
        Ok(
            json!({"contract_version":1,"sdk_version":env!("CARGO_PKG_VERSION"),"project":self.project,"consent":self.epoch().is_ok(),"pending":files.len()-bad,"quarantined":bad,"dropped":read(&self.dir.join("lost")).unwrap_or(json!(0))}),
        )
    }
    pub fn revoke(&self) -> Result<()> {
        if !self.dir.try_exists()? {
            return Ok(());
        }
        let _g = self.guard()?;
        remove(&self.dir.join("consent"))?;
        for f in self.files()? {
            remove(&f)?
        }
        for name in ["context", "retry", "lost"] {
            remove(&self.dir.join(name))?
        }
        Ok(())
    }
    fn prune(&self, room: usize) -> Result<()> {
        let mut files = self.files()?;
        let mut dropped = 0;
        let mut keep = Vec::new();
        for p in files.drain(..) {
            let t = p
                .file_name()
                .unwrap()
                .to_string_lossy()
                .split('-')
                .next()
                .and_then(|v| v.parse::<i64>().ok());
            if t.is_some_and(|v| v < now() - WEEK * 1000) {
                remove(&p)?;
                dropped += 1
            } else {
                keep.push(p)
            }
        }
        let excess = (keep.len() + room).saturating_sub(MAX_COUNT);
        if excess > 0 {
            keep.sort_by_cached_key(|p| {
                p.extension().unwrap() != "bad"
                    && read(p).is_ok_and(|v| v["event"]["severity"] == "fatal")
            });
            for p in keep.into_iter().take(excess) {
                remove(&p)?;
                dropped += 1
            }
        }
        if dropped > 0 {
            let f = self.dir.join("lost");
            let n = read(&f).ok().and_then(|v| v.as_u64()).unwrap_or_default();
            save(&f, n.saturating_add(dropped).to_string().as_bytes())?
        }
        Ok(())
    }
    pub fn next(&self) -> Result<Option<Record>> {
        let _g = self.guard()?;
        let epoch = self.epoch()?;
        self.prune(0)?;
        for path in self.files()? {
            if path.extension().unwrap() != "event" {
                continue;
            }
            if let Ok(v) = read(&path)
                && v["epoch"] == epoch
                && v["project"] == self.project
                && v["sha256"] == digest(&serde_json::to_vec(&v["event"])?)
            {
                let retry = read(&self.dir.join("retry")).unwrap_or(V::Null);
                let same = retry["id"] == v["event"]["event_id"];
                return Ok(Some(Record {
                    event: v["event"].clone(),
                    path,
                    epoch,
                    attempt: if same {
                        retry["attempt"].as_u64().unwrap_or(0)
                    } else {
                        0
                    },
                    after: if same {
                        retry["after"].as_i64().unwrap_or(0)
                    } else {
                        0
                    },
                }));
            }
            fs::rename(&path, path.with_extension("bad"))?;
        }
        Ok(None)
    }
    pub fn allowed(&self, r: &Record) -> bool {
        self.epoch().is_ok_and(|v| v == r.epoch) && regular(&r.path)
    }
    pub fn finish(&self, r: Record, outcome: Outcome) -> Result<()> {
        let _g = self.guard()?;
        if !self.allowed(&r) {
            return Ok(());
        }
        let retry = self.dir.join("retry");
        match outcome {
            Outcome::Sent => remove(&r.path)?,
            Outcome::Reject => fs::rename(&r.path, r.path.with_extension("bad"))?,
            Outcome::Retry(ms) => {
                return save(
                    &retry,
                    &serde_json::to_vec(
                        &json!({"id":r.event["event_id"],"attempt":r.attempt.saturating_add(1),"after":now().saturating_add(ms)}),
                    )?,
                );
            }
        }
        remove(&retry)
    }
}
pub enum Outcome {
    Sent,
    Reject,
    Retry(i64),
}
pub struct Record {
    pub event: V,
    path: PathBuf,
    epoch: String,
    pub after: i64,
    pub attempt: u64,
}

#[derive(Clone)]
struct Launch {
    id: String,
    channel: String,
    next_window: Arc<std::sync::atomic::AtomicU64>,
}
#[derive(Clone)]
pub struct Client {
    queue: Queue,
    epoch: String,
    build: String,
    active: Arc<AtomicBool>,
    session: Arc<std::sync::Mutex<Option<Launch>>>,
    monitor: Arc<std::sync::Mutex<Option<monitor::Monitor>>>,
    game: Arc<std::sync::Mutex<serde_json::Map<String, V>>>,
}
impl Client {
    pub fn init(root: &Path, project: &str, build: &str, consent: bool) -> Result<Self> {
        let queue = Queue::at(root, project)?;
        if !consent {
            queue.revoke()?;
            bail!("consent_denied")
        }
        ensure!(id(build), "invalid_build");
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&queue.dir)?;
        let _g = queue.guard()?;
        let file = queue.dir.join("consent");
        if !file.try_exists()? {
            for p in queue.files()? {
                remove(&p)?
            }
            for f in ["context", "retry"] {
                remove(&queue.dir.join(f))?
            }
            save(
                &file,
                &serde_json::to_vec(&json!({"epoch":uid(),"project":project}))?,
            )?
        }
        let epoch = queue.epoch()?;
        Ok(Self {
            queue,
            epoch,
            build: build.into(),
            active: Arc::new(AtomicBool::new(true)),
            session: Arc::default(),
            monitor: Arc::default(),
            game: Arc::default(),
        })
    }
    fn context(&self) -> Result<V> {
        ensure!(
            self.active.load(Ordering::Acquire) && self.queue.epoch()? == self.epoch,
            "consent_denied"
        );
        let mut v = read(&self.queue.dir.join("context")).unwrap_or(V::Null);
        if v["build"] != self.build || !v["crumbs"].is_array() || !v["tags"].is_object() {
            v = json!({"build":self.build,"tags":{},"crumbs":[]})
        }
        v["tags"].as_object_mut().unwrap().remove("map");
        v["crumbs"].as_array_mut().unwrap().retain(|x| {
            x["time"]
                .as_i64()
                .is_some_and(|t| (now() - 60000..=now()).contains(&t))
        });
        Ok(v)
    }
    fn change(&self, edit: impl FnOnce(&mut V) -> Result<()>) -> Result<()> {
        let _g = self.queue.guard()?;
        let mut v = self.context()?;
        edit(&mut v)?;
        let data = serde_json::to_vec(&v)?;
        ensure!(data.len() <= MAX_RECORD, "context_full");
        save(&self.queue.dir.join("context"), &data)
    }
    pub fn breadcrumb(&self, category: &str, action: &str) -> Result<()> {
        ensure!(
            id(category) && category.len() <= 48 && action.len() <= 192,
            "invalid_breadcrumb"
        );
        self.change(|v| {
            let a = v["crumbs"].as_array_mut().unwrap();
            if a.len() >= 128 {
                a.remove(0);
            }
            let action = shnir_core::scrub(action);
            a.push(json!({"time":now(),"at":stamp(),"category":category,"action":action}));
            Ok(())
        })
    }
    /// Optional per-process labels. An empty value disables a field for future records.
    pub fn game_field(&self, key: &str, value: &str) -> Result<()> {
        ensure!(
            self.active.load(Ordering::Acquire) && self.queue.epoch()? == self.epoch,
            "consent_denied"
        );
        let label = shnir_core::game_value(key, value).context("unknown_game_field")?;
        let mut game = self
            .game
            .lock()
            .map_err(|_| anyhow::anyhow!("game_context_unavailable"))?;
        if value.is_empty() {
            game.remove(key);
        } else {
            game.insert(key.to_owned(), json!(label));
        }
        Ok(())
    }
    pub fn tag(&self, key: &str, value: &str) -> Result<()> {
        if key == "map" {
            return self.game_field(key, value);
        }
        ensure!(
            id(key) && key.len() <= 48 && value.len() <= 192,
            "invalid_tag"
        );
        self.change(|v| {
            let mut safe = json!({"tags":{(key):value}});
            shnir_core::sanitize(&mut safe);
            ensure!(safe["tags"].get(key).is_some(), "private_tag");
            ensure!(
                v["tags"].get(key).is_some() || v["tags"].as_object().unwrap().len() < 30,
                "tag_limit"
            );
            v["tags"][key] = safe["tags"][key].clone();
            Ok(())
        })
    }
    pub fn start_session(&self, channel: &str) -> Result<String> {
        self.start_with_id(channel, &uid())
    }
    fn start_with_id(&self, channel: &str, sid: &str) -> Result<String> {
        ensure!(
            sid.len() == 32 && sid.bytes().all(|b| b.is_ascii_hexdigit()),
            "bad_session"
        );
        ensure!(id(channel), "bad_channel");
        let mut current = self
            .session
            .try_lock()
            .map_err(|_| anyhow::anyhow!("session_busy"))?;
        ensure!(current.is_none(), "already_started");
        let launch = Launch {
            id: sid.into(),
            channel: channel.into(),
            next_window: Arc::default(),
        };
        self.record("session_start", "Start", "", &[], Some(&launch))?;
        let sid = launch.id.clone();
        *current = Some(launch);
        Ok(sid)
    }
    pub fn end_session(&self) -> Result<String> {
        let mut current = self
            .session
            .try_lock()
            .map_err(|_| anyhow::anyhow!("session_busy"))?;
        ensure!(current.is_some(), "no_session");
        self.stop_monitor()?;
        let eid = self.record("session_end", "Exit", "", &[], current.as_ref())?;
        *current = None;
        Ok(eid)
    }
    pub fn crash(&self, kind: &str, message: &str) -> Result<String> {
        let launch = self
            .session
            .try_lock()
            .map_err(|_| anyhow::anyhow!("session_busy"))?
            .clone();
        self.record("crash", kind, message, &[], launch.as_ref())
    }
    pub fn capture(&self, kind: &str, message: &str) -> Result<String> {
        self.exception(kind, message, &[])
    }
    pub fn exception(&self, kind: &str, message: &str, frames: &[String]) -> Result<String> {
        let launch = self
            .session
            .try_lock()
            .map_err(|_| anyhow::anyhow!("session_busy"))?
            .clone();
        self.record(
            if kind == "RustPanic" {
                "crash"
            } else {
                "error"
            },
            kind,
            message,
            frames,
            launch.as_ref(),
        )
    }
    fn record(
        &self,
        event_kind: &str,
        kind: &str,
        message: &str,
        frames: &[String],
        launch: Option<&Launch>,
    ) -> Result<String> {
        self.record_extra(event_kind, kind, message, frames, launch, V::Null)
    }
    fn record_extra(
        &self,
        event_kind: &str,
        kind: &str,
        message: &str,
        frames: &[String],
        launch: Option<&Launch>,
        extra: V,
    ) -> Result<String> {
        ensure!(
            id(kind)
                && message.len() <= 1800
                && frames.len() <= 32
                && frames.iter().all(|s| s.len() <= 280),
            "invalid_event"
        );
        let _g = self.queue.guard()?;
        let mut ctx = self.context()?;
        let eid = uid();
        let frames: Vec<_> = frames.iter().map(|s| json!({"function":s})).collect();
        ctx["tags"]["sdk_version"] = json!(env!("CARGO_PKG_VERSION"));
        let severity = match event_kind {
            "crash" => "fatal",
            "error" => "error",
            "hang" => "warning",
            _ => "info",
        };
        let mut event = json!({"schema_version":1,"event_id":eid,"occurred_at":stamp(),"severity":severity,"kind":event_kind,"environment":"game","component":"sdk","build_id":self.build,"exception":{"type":kind,"message":message,"frames":frames},"breadcrumbs":ctx["crumbs"],"tags":ctx["tags"]});
        let game = self
            .game
            .lock()
            .map_err(|_| anyhow::anyhow!("game_context_unavailable"))?
            .clone();
        if !game.is_empty() {
            event["game"] = V::Object(game);
            if event["game"]["map"].is_string() {
                event["tags"]["map"] = event["game"]["map"].clone();
            }
        }
        if let Some(s) = launch {
            event["session_id"] = json!(s.id);
            event["channel"] = json!(s.channel)
        }
        if event_kind == "performance" {
            event["performance"] = extra;
        } else if matches!(event_kind, "hang" | "recovered") {
            event["episode_id"] = extra;
        }
        if event_kind.starts_with("session_") || matches!(event_kind, "performance" | "recovered") {
            event.as_object_mut().unwrap().remove("exception");
            event.as_object_mut().unwrap().remove("breadcrumbs");
        }
        shnir_core::sanitize(&mut event);
        let bytes = serde_json::to_vec(
            &json!({"event":event,"project":self.queue.project,"epoch":self.epoch,"sha256":digest(&serde_json::to_vec(&event)?)}),
        )?;
        ensure!(bytes.len() <= MAX_RECORD, "too_large");
        self.queue.prune(1)?;
        save(
            &self.queue.dir.join(format!("{}-{eid}.event", now())),
            &bytes,
        )?;
        Ok(eid)
    }
    pub fn revoke(&self) -> Result<()> {
        self.stop_monitor()?;
        self.queue.revoke()
    }
    // Capture commits before returning. Flush never performs a network operation.
    pub fn flush(&self, timeout: Duration) -> Result<()> {
        ensure!(!timeout.is_zero(), "timeout");
        ensure!(self.queue.epoch()? == self.epoch, "consent_denied");
        Ok(())
    }
    pub fn shutdown(self) -> Result<()> {
        self.stop_monitor()?;
        self.active.store(false, Ordering::Release);
        self.flush(Duration::from_secs(1))
    }
    pub fn install_panic_hook(&self) {
        let previous = std::panic::take_hook();
        let client = self.clone();
        std::panic::set_hook(Box::new(move |info| {
            thread_local! {static ACTIVE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
            ACTIVE.with(|active| {
                if !active.replace(true) {
                    let _ = client.capture("RustPanic", "panic during execution");
                    active.set(false);
                }
            });
            previous(info)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_game_context() -> Result<()> {
        let root = std::env::temp_dir().join(uid());
        let sdk = Client::init(&root, "game", "build", true)?;
        assert!(sdk.game_field("serial", "private").is_err());
        sdk.game_field("driver", "private")?;
        sdk.game_field("gpu", "amd-rdna3")?;
        sdk.game_field("map", "C:/private/scene")?;
        sdk.game_field("content", "v042")?;
        sdk.game_field("content", "")?;
        sdk.start_session("qa")?;
        let item = sdk.queue.next()?.unwrap();
        assert_eq!(
            item.event["game"],
            json!({"driver":"unknown","gpu":"amd-rdna3","map":"unknown"})
        );
        assert!(!item.event.to_string().contains("private"));
        sdk.revoke()?;
        assert!(sdk.game_field("ram", "8-15").is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn budget_and_consent() -> Result<()> {
        let root = std::env::temp_dir().join(uid());
        let sdk = Client::init(&root, "game", "build", true)?;
        let q = &sdk.queue;
        assert!(sdk.tag("password", "private").is_err());
        for i in 0..130 {
            sdk.breadcrumb("ui", &i.to_string())?;
        }
        sdk.capture("Error", "password=private")?;
        let item = q.next()?.unwrap();
        assert_eq!(item.event["breadcrumbs"].as_array().unwrap().len(), 128);
        assert_eq!(item.event["breadcrumbs"][0]["action"], "2");
        assert!(!item.event.to_string().contains("private"));
        fs::write(q.dir.join("partial.tmp"), b"{")?;
        assert_eq!(q.next()?.unwrap().event, item.event);
        assert!(!q.dir.join("partial.tmp").exists());
        let mut ctx = read(&q.dir.join("context"))?;
        ctx["crumbs"][0]["time"] = json!(now() - 61000);
        save(&q.dir.join("context"), &serde_json::to_vec(&ctx)?)?;
        assert_eq!(sdk.context()?["crumbs"].as_array().unwrap().len(), 127);
        for i in 0..MAX_COUNT {
            fs::write(q.dir.join(format!("{}-{i}.bad", now())), b"invalid")?;
        }
        sdk.capture("Error", "after quota")?;
        assert_eq!(q.files()?.len(), MAX_COUNT);
        assert_eq!(q.status()?["dropped"], 2);
        sdk.revoke()?;
        assert!(q.files()?.is_empty());
        assert!(!q.allowed(&item));
        let fresh = Client::init(&root, "game", "build", true)?;
        assert!(sdk.capture("Error", "stale session").is_err());
        let cloned = fresh.clone();
        fresh.shutdown()?;
        assert!(cloned.capture("Error", "closed session").is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
