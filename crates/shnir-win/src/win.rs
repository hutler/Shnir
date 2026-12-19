use super::*;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use uuid::Uuid;

const MAX_RESULT: usize = 1024 * 1024;
unsafe extern "C" {
    fn prepare_job(dir: *const u16, name: *const u16) -> u32;
    fn launch_job(
        dir: *const u16,
        name: *const u16,
        cmd: *const u16,
        out: *mut u8,
        len: u32,
        timeout: u32,
    ) -> i32;
}
struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_err() {
            eprintln!("Win64 worker cleanup failed");
        }
    }
}
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
fn copy(path: &Path, dest: PathBuf, limit: u64) -> io::Result<()> {
    let mut input = File::open(path)?;
    let meta = input.metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut output = File::create_new(dest)?;
    if io::copy(&mut io::Read::take(&mut input, limit + 1), &mut output)? != meta.len() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}
fn failure(status: &str) -> Value {
    json!({"status":status,"reason":status})
}
pub(super) fn invoke(mode: &str, dump: Option<&Path>, files: &[PathBuf]) -> Value {
    let response = run(mode, dump, files, 60_000).unwrap_or_else(|_| failure("staging_failed"));
    if valid_response(mode, &response) {
        response
    } else {
        failure("invalid_response")
    }
}
// Treat the subprocess output as untrusted. In particular it cannot pass a path,
// a log or an arbitrary JSON subtree to a downstream MCP consumer.
fn valid_response(mode: &str, v: &Value) -> bool {
    fn text(v: &Value) -> bool {
        v.as_str().is_some_and(|s| {
            s.len() <= 240
                && !s.contains(['\\', '/'])
                && !s.replace("::", "").contains(':')
                && !s.chars().any(char::is_control)
        })
    }
    fn identity(v: &Value) -> bool {
        let Some(guid) = v["guid"].as_str() else {
            return false;
        };
        let Some(age) = v["age"].as_u64() else {
            return false;
        };
        if guid.is_empty() {
            return age == 0 && v["debug_id"] == "";
        }
        guid.len() == 32
            && guid.bytes().all(|c| c.is_ascii_hexdigit())
            && (1..=u32::MAX as u64).contains(&age)
            && v["debug_id"] == format!("{guid}-{age}")
    }
    fn only(v: &Value, fields: &[&str]) -> bool {
        v.as_object()
            .is_some_and(|o| o.keys().all(|key| fields.contains(&key.as_str())))
    }
    if !text(&v["status"]) {
        return false;
    }
    if v["status"] == "matched" {
        return mode == "identity"
            && only(v, &["status", "guid", "age", "debug_id", "kind"])
            && identity(v)
            && v["guid"] != ""
            && matches!(v["kind"].as_str(), Some("image" | "pdb"));
    }
    if !matches!(v["status"].as_str(), Some("complete" | "partial")) {
        return v["status"] == v["reason"] && only(v, &["status", "reason"]);
    }
    mode == "inspect"
        && only(
            v,
            &[
                "status",
                "reason",
                "thread_id",
                "exception_code",
                "stack_complete",
                "modules",
                "frames",
            ],
        )
        && text(&v["reason"])
        && text(&v["exception_code"])
        && v["thread_id"].is_u64()
        && v["stack_complete"].is_boolean()
        && v["modules"].as_array().is_some_and(|modules| {
            modules.len() <= 2048
                && modules.iter().all(|m| {
                    only(m, &["guid", "age", "debug_id", "module", "base", "size"])
                        && identity(m)
                        && text(&m["module"])
                        && text(&m["base"])
                        && m["size"].is_u64()
                })
        })
        && v["frames"].as_array().is_some_and(|frames| {
            frames.len() <= 64
                && frames.iter().all(|f| {
                    only(
                        f,
                        &[
                            "guid", "age", "debug_id", "module", "rva", "quality", "project",
                            "function", "file", "line",
                        ],
                    ) && identity(f)
                        && text(&f["module"])
                        && f["rva"].is_u64()
                        && f["project"].is_boolean()
                        && (f["function"].is_null() || text(&f["function"]))
                        && (f["file"].is_null() || text(&f["file"]))
                        && (f["line"].is_null() || f["line"].is_u64())
                        && matches!(f["quality"].as_str(), Some("address" | "line" | "function"))
                })
        })
}
fn run(mode: &str, dump: Option<&Path>, files: &[PathBuf], timeout: u32) -> io::Result<Value> {
    if files.len() > 128 {
        return Ok(failure("file_limit"));
    }
    let id = format!("Shnir.{}", Uuid::new_v4().simple());
    let path = std::env::temp_dir().join(&id);
    let name = wide(Path::new(&id));
    let dir = wide(&path);
    // SAFETY: NUL terminated buffers live for the duration of both native calls.
    if unsafe { prepare_job(dir.as_ptr(), name.as_ptr()) } != 0 {
        return Ok(failure("isolation_unavailable"));
    }
    let scratch = Scratch(path);
    File::create_new(scratch.0.join("shnir-worker.exe"))?.write_all(include_bytes!(concat!(
        env!("OUT_DIR"),
        "/shnir-worker.exe"
    )))?;
    if let Some(dump) = dump {
        copy(dump, scratch.0.join("crash.dmp"), 64 << 20)?
    }
    for (i, p) in files.iter().enumerate() {
        copy(p, scratch.0.join(format!("input{i}.pdb")), 1u64 << 32)?;
    }
    let cmd = wide(Path::new(&format!(
        "shnir-worker.exe {mode} {}",
        files.len()
    )));
    let mut buf = vec![0; MAX_RESULT];
    // SAFETY: all inputs are NUL terminated. launch_job writes at most len bytes.
    let n = unsafe {
        launch_job(
            dir.as_ptr(),
            name.as_ptr(),
            cmd.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            timeout,
        )
    };
    Ok(match n {
        -1 => failure("timeout"),
        -2 => failure("isolation_unavailable"),
        n if n > 0 => serde_json::from_slice::<Value>(&buf[..n as usize])
            .ok()
            .filter(|v| v["status"].is_string())
            .unwrap_or_else(|| failure("invalid_response")),
        _ => failure("failed"),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_unexpected_response() {
        let mut v = json!({"status":"partial","reason":"symbols_missing","exception_code":"0x1","thread_id":1,
            "stack_complete":false,"modules":[],"frames":[{"module":"test.exe","guid":"","age":0,
            "debug_id":"","rva":42,"quality":"address","project":true}]});
        assert!(valid_response("inspect", &v));
        v["frames"][0]["file"] = json!("C:\\user\\test.cpp");
        assert!(!valid_response("inspect", &v));
        v["frames"][0]["file"] = json!("test.cpp");
        v["raw"] = json!("private");
        assert!(!valid_response("inspect", &v));
    }
    #[test]
    fn containment() {
        let name = format!("private-{}", Uuid::new_v4().simple());
        let temp = std::env::temp_dir().join(&name);
        fs::create_dir(&temp).unwrap();
        let private = Scratch(temp);
        for file in ["admin.token", "other-project.dmp"] {
            fs::write(private.0.join(file), b"fixture").unwrap();
        }
        let mode = format!("probe {name}");
        let result = run(&mode, None, &[], 10000).unwrap();
        assert_eq!(result["status"], "isolated", "{result}");
        assert_eq!(
            run("limits", None, &[], 10000).unwrap()["status"],
            "limited"
        );
        assert_eq!(
            run("overflow", None, &[], 10000).unwrap()["status"],
            "failed"
        );
        assert_eq!(run("hang", None, &[], 300).unwrap()["status"], "timeout");
        assert_eq!(run(&mode, None, &[], 10000).unwrap()["status"], "isolated");
    }
}
