//! Offline, signed two-slot installation. The selector is the only activation point.
use super::*;
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use shnir_store::{hash, uid};
use std::{collections::BTreeMap, fs::File, io, process::Command};

#[derive(clap::Args)]
pub struct Options {
    #[arg(
        long,
        required_unless_present = "rollback",
        conflicts_with = "rollback"
    )]
    package: Option<PathBuf>,
    /// Raw Ed25519 public key from a trusted source outside the downloaded package.
    #[arg(long)]
    public_key: PathBuf,
    /// Optional initial project and owner, same format as deploy plan.
    #[arg(long, conflicts_with = "rollback")]
    config: Option<PathBuf>,
    /// Expected version of the previous slot. A repeat on that version is a no-op.
    #[arg(long)]
    rollback: Option<String>,
    #[arg(long)]
    approve: Option<String>,
    /// Explicit acknowledgement of reviewed writes since activation.
    #[arg(long)]
    reconciled: Option<String>,
}
fn digest(p: &Path) -> Result<String> {
    ensure!(p.symlink_metadata()?.is_file(), "unsafe_path");
    let mut h = Sha256::new();
    io::copy(&mut File::open(p)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
fn package(dir: &Path, key: &[u8]) -> Result<(V, String)> {
    ensure!(dir.symlink_metadata()?.is_dir(), "unsafe_path");
    let bytes = fs::read(dir.join("manifest.json"))?;
    ensure!(
        bytes.len() <= 4_194_304
            && UnparsedPublicKey::new(&ED25519, key)
                .verify(&bytes, &fs::read(dir.join("manifest.sig"))?)
                .is_ok(),
        "invalid_signature"
    );
    let m = shnir_protocol::parse(&bytes)?;
    ensure!(
        m["product"] == "shnir"
            && m["format"] == 1
            && m["platform"] == format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
            && m["version"].is_string(),
        "unsupported_package"
    );
    let files = m["files"].as_object().context("invalid_package")?;
    ensure!(
        files.contains_key(exe()) && files.contains_key("LICENSE"),
        "invalid_package"
    );
    for (name, expected) in files {
        let mut path = dir.join("payload");
        for part in name.split('/') {
            ensure!(
                path.symlink_metadata()?.is_dir()
                    && shnir_protocol::id(part)
                    && !part.ends_with('.'),
                "unsafe_path"
            );
            path.push(part);
        }
        ensure!(expected == &digest(&path)?, "hash_mismatch");
    }
    Ok((m, hash(bytes)))
}
fn exe() -> &'static str {
    if cfg!(windows) { "shnir.exe" } else { "shnir" }
}
fn tree(root: &Path, rel: &Path, out: &mut BTreeMap<String, String>) -> Result<()> {
    ensure!(root.join(rel).symlink_metadata()?.is_dir(), "unsafe_path");
    for ent in fs::read_dir(root.join(rel))? {
        let ent = ent?;
        let child = rel.join(ent.file_name());
        if child == Path::new("server.lock") {
            continue;
        }
        if ent.file_type()?.is_dir() {
            tree(root, &child, out)?
        } else {
            out.insert(
                child.to_str().context("unsafe_path")?.into(),
                digest(&ent.path())?,
            );
        }
    }
    Ok(())
}
fn snapshot(data: &Path) -> Result<(BTreeMap<String, String>, String)> {
    let mut files = BTreeMap::new();
    tree(data, Path::new(""), &mut files)?;
    ensure!(
        files.contains_key("shnir.db") && files.contains_key("admin.token"),
        "incomplete_installation"
    );
    let id = hash(serde_json::to_vec(&files)?);
    Ok((files, id))
}
fn copy(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to.parent().context("unsafe_path")?)?;
    ensure!(!to.try_exists()?, "unsafe_path");
    fs::copy(from, to)?;
    File::options().write(true).open(to)?.sync_all()?;
    Ok(())
}
fn lock(path: &Path, create: bool) -> Result<File> {
    let f = File::options()
        .read(true)
        .write(true)
        .create(create)
        .open(path)?;
    f.try_lock().context("stop_service")?;
    Ok(f)
}
fn slot(root: &Path, item: &V) -> Result<PathBuf> {
    let s = item["slot"].as_str().context("invalid_selector")?;
    ensure!(
        s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid_selector"
    );
    let path = root.join(s);
    ensure!(path.symlink_metadata()?.is_dir(), "unsafe_path");
    Ok(path)
}
fn inspect(path: &Path, action: &str) -> Result<V> {
    let result = Command::new(path.join("payload").join(exe()))
        .arg("--data-dir")
        .arg(path.join("data"))
        .args(["--json", action])
        .env_remove("SHNIR_TOKEN_FILE")
        .env_remove("SHNIR_URL")
        .output()?;
    ensure!(result.status.success(), "candidate_failed");
    Ok(serde_json::from_slice(&result.stdout)?)
}
// Only owns the fresh randomly named directory created in this process.
#[derive(Default)]
struct Pending(Option<PathBuf>);
impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take()
            && fs::remove_dir_all(&dir).is_err()
        {
            eprintln!("Inactive candidate needs owner cleanup");
        }
    }
}
fn execute(root: &Path, o: &Options) -> Result<V> {
    ensure!(root.is_absolute(), "absolute_root_required");
    let key = fs::read(&o.public_key)?;
    let selector = root.join("active.json");
    let old = if selector.try_exists()? {
        read(&selector)?
    } else {
        V::Null
    };
    let current = &old["current"];
    let previous = &old["previous"];
    let mut held = Vec::new();
    let mut files = BTreeMap::new();
    let mut fingerprint = String::new();
    let mut from = PathBuf::new();
    if !old.is_null() {
        let path = slot(root, current)?;
        let (_, id) = package(&path, &key)?;
        ensure!(current["manifest"] == id, "invalid_selector");
        from = path.join("data");
        held.push(lock(&from.join("server.lock"), false)?);
        (files, fingerprint) = snapshot(&from)?;
    } else if root.try_exists()? {
        ensure!(
            root.symlink_metadata()?.is_dir()
                && fs::read_dir(root)?
                    .all(|entry| entry.is_ok_and(|e| e.file_name() == "setup.lock"
                        && e.file_type().is_ok_and(|t| t.is_file()))),
            "unmanaged_root"
        );
    }
    let config = o.config.as_ref().map(fs::read).transpose()?;
    if let Some(b) = &config {
        deploy::validated(b).context("invalid_config")?;
        ensure!(
            old.is_null() || files.get("deploy.json") == Some(&hash(b)),
            "invalid_config"
        );
    }
    let rollback = o.rollback.is_some();
    let source = if let Some(v) = &o.rollback {
        if current["version"] == *v {
            return Ok(json!({"changed":false,"status":"unchanged","current":current}));
        }
        ensure!(previous["version"] == *v, "rollback_unavailable");
        slot(root, previous)?
    } else {
        o.package.clone().context("invalid_package")?
    };
    let (manifest, id) = package(&source, &key)?;
    if current["manifest"] == id {
        return Ok(json!({"changed":false,"status":"unchanged","current":current}));
    }
    let changed_since = rollback && current["snapshot"] != fingerprint;
    if rollback {
        let data = source.join("data");
        held.push(lock(&data.join("server.lock"), false)?);
        ensure!(
            previous["manifest"] == id && previous["snapshot"] == snapshot(&data)?.1,
            "previous_changed"
        );
    }
    let action = if rollback {
        "rollback"
    } else if old.is_null() {
        "install"
    } else {
        "upgrade"
    };
    let absolute = std::path::absolute(root)?;
    let plan = json!({"action":action,"root":absolute,"config_sha256":config.as_ref().map(hash),"expires_at":(shnir_store::now()/900+1)*900,"before":old,"snapshot":fingerprint,"manifest":id,"version":manifest["version"],"reconciliation_required":changed_since});
    let approval = hash(plan.to_string());
    let Some(provided) = &o.approve else {
        return Ok(json!({"status":"planned","changed":false,"plan":plan,"approve":approval}));
    };
    ensure!(provided == &approval, "stale_plan");
    ensure!(
        !changed_since || o.reconciled.as_deref() == Some(&approval),
        "reconcile_writes"
    );
    if !root.try_exists()? {
        private_dir(root)?
    }
    let _guard = lock(&root.join("setup.lock"), true)?;
    ensure!(
        if old.is_null() {
            !selector.try_exists()?
        } else {
            read(&selector)? == old
        },
        "stale_plan"
    );
    let mut before = current.clone();
    if !before.is_null() {
        before["snapshot"] = json!(fingerprint)
    }
    let mut pending = Pending::default();
    let next = if rollback {
        previous.clone()
    } else {
        let name = uid();
        let dst = root.join(&name);
        private_dir(&dst)?;
        pending.0 = Some(dst.clone());
        for path in manifest["files"]
            .as_object()
            .context("invalid_package")?
            .keys()
        {
            copy(
                &source.join("payload").join(path),
                &dst.join("payload").join(path),
            )?;
        }
        for path in ["manifest.json", "manifest.sig"] {
            copy(&source.join(path), &dst.join(path))?;
        }
        ensure!(package(&dst, &key)?.1 == id, "hash_mismatch");
        let data = dst.join("data");
        if old.is_null() {
            if let Some(bytes) = config {
                secret_file(&dst.join("settings.json"), &bytes)?;
                inspect(&dst, "stage-deploy")?;
            } else {
                inspect(&dst, "init")?;
            }
        } else {
            private_dir(&data)?;
            for file in files.keys() {
                copy(&from.join(file), &data.join(file))?
            }
            ensure!(snapshot(&data)?.1 == fingerprint, "snapshot_mismatch");
            let checked = inspect(&dst, "prepare-candidate")?;
            ensure!(
                checked["ok"] == true && checked["schema"] == manifest["schema"],
                "migration_failed"
            );
        }
        let check = inspect(&dst, "doctor")?;
        ensure!(
            check["ok"] == true && check["client_version"] == manifest["version"],
            "candidate_failed"
        );
        json!({"slot":name,"version":manifest["version"],"manifest":id,"snapshot":snapshot(&data)?.1})
    };
    let state = json!({"current":next,"previous":before});
    let tmp = root.join(format!("{}.tmp", uid()));
    secret_file(&tmp, &serde_json::to_vec(&state)?)?;
    fs::rename(tmp, selector)?;
    pending.0 = None;
    #[cfg(unix)]
    File::open(root)?.sync_all()?;
    Ok(json!({"status":"activated","changed":true,"current":next,"previous":before}))
}
pub fn run(root: &Path, o: &Options) -> V {
    match execute(root, o) {
        Ok(mut value) => {
            value["schema_version"] = json!(1);
            value
        }
        Err(err) => {
            let (code, next) = match err.to_string().as_str() {
                "invalid_signature" | "hash_mismatch" | "invalid_package" | "unsafe_path" => {
                    ("untrusted_package", "check_trusted_key_and_package")
                }
                "unsupported_package" => ("unsupported_package", "check_platform_and_version"),
                "stop_service" => ("installation_busy", "stop_service_and_retry"),
                "stale_plan" => ("stale_plan", "plan_again"),
                "reconcile_writes" => ("reconcile_writes", "review_new_data_before_rollback"),
                "rollback_unavailable" | "previous_changed" => {
                    ("rollback_unavailable", "verify_backup")
                }
                "absolute_root_required" => (
                    "absolute_root_required",
                    "supply_absolute_installation_directory",
                ),
                "invalid_config" => ("invalid_config", "check_initial_config_or_omit_for_upgrade"),
                "unmanaged_root" => ("unmanaged_root", "select_new_directory"),
                "candidate_failed" | "migration_failed" => {
                    ("candidate_failed", "check_active_selector_and_candidate")
                }
                _ => ("setup_failed", "inspect_active_selector_before_retry"),
            };
            json!({"schema_version":1,"error":{"code":code,"next":next}})
        }
    }
}
