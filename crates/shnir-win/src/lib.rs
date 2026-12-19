//! Public boundary: Rust never passes a user-controlled name to the native worker.
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn identity(path: &Path) -> Value {
    invoke("identity", None, &[path.to_owned()])
}
pub fn inspect(dump: &Path, files: &[PathBuf]) -> Value {
    invoke("inspect", Some(dump), files)
}

#[cfg(not(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")))]
fn invoke(_: &str, _: Option<&Path>, _: &[PathBuf]) -> Value {
    json!({"status":"unsupported_platform","reason":"unsupported_platform"})
}

#[cfg(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc"))]
mod win;
#[cfg(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc"))]
use win::invoke;

#[test]
#[cfg(not(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc")))]
fn unsupported_platform_does_not_open_files() {
    let path = Path::new("absent");
    assert_eq!(inspect(path, &[])["status"], "unsupported_platform");
    assert_eq!(identity(path)["status"], "unsupported_platform");
}
