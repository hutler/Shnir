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

/// A long-lived service must not keep the calling agent's JSON pipes open.
/// Only used by the short-lived deploy command, before spawning its one child.
#[cfg(windows)]
pub fn private_stdio() {
    unsafe extern "system" {
        fn GetStdHandle(kind: u32) -> *mut std::ffi::c_void;
        fn SetHandleInformation(handle: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
    }
    for kind in [-10i32, -11, -12] {
        // SAFETY: standard handles are borrowed, not closed. A missing handle is a no-op.
        unsafe {
            let handle = GetStdHandle(kind as u32);
            if !handle.is_null() && handle as isize != -1 {
                SetHandleInformation(handle, 1, 0);
            }
        }
    }
}
