use super::*;
use std::panic::{AssertUnwindSafe, catch_unwind};

#[repr(C)]
pub struct Text {
    ptr: *const u8,
    len: usize,
}
impl Text {
    unsafe fn get<'a>(self) -> Result<&'a str> {
        ensure!(self.len <= 16384, "length");
        if self.len == 0 {
            return Ok("");
        }
        ensure!(!self.ptr.is_null(), "null");
        let bytes = unsafe { std::slice::from_raw_parts(self.ptr, self.len) };
        Ok(std::str::from_utf8(bytes)?)
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn shnir_abi() -> u32 {
    1
}
// All inputs are borrowed until return. See sdk/cpp/shnir.h for the pointer contract.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shnir_init(
    root: Text,
    project: Text,
    build: Text,
    consent: u32,
) -> *mut Client {
    catch_unwind(|| unsafe {
        if consent > 1 {
            return None;
        }
        let path = root.get().ok()?;
        if path.is_empty() {
            return None;
        }
        let client = Client::init(
            Path::new(path),
            project.get().ok()?,
            build.get().ok()?,
            consent == 1,
        )
        .ok()?;
        Some(Box::into_raw(Box::new(client)))
    })
    .ok()
    .flatten()
    .unwrap_or(std::ptr::null_mut())
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shnir_call(
    client: *const Client,
    op: u32,
    a: Text,
    b: Text,
    n: u32,
) -> i32 {
    let result = catch_unwind(AssertUnwindSafe(|| unsafe {
        let c = client.as_ref().ok_or_else(|| anyhow::anyhow!("null"))?;
        let (a, b) = (a.get()?, b.get()?);
        match op {
            1 => c.tag(a, b),
            2 => c.breadcrumb(a, b),
            3 => c.capture(a, b).map(|_| ()),
            4 => c.flush(Duration::from_millis(n.into())),
            5 => c.revoke(),
            7 => c.start_session(a).map(|_| ()),
            8 => c.end_session().map(|_| ()),
            9 => c.crash(a, b).map(|_| ()),
            10 => c.start_with_id(a, b).map(|_| ()),
            12 => c.start_monitor(a),
            13 => c.frame_us(n),
            14 => c.memory_mib(
                (!a.is_empty()).then(|| a.parse()).transpose()?,
                (!b.is_empty()).then(|| b.parse()).transpose()?,
            ),
            15 if n <= 1 => c.pause_monitor(n == 1),
            16 => c.stop_monitor(),
            11 => {
                // UE mirrors accepted values to its own crash context. Reject raw strings.
                ensure!(
                    b.is_empty() || shnir_core::game_value(a, b) == Some(b),
                    "invalid_game_label"
                );
                c.game_field(a, b)
            }
            6 => {
                ensure!(b.len() <= 16384, "too_large");
                let v: V = serde_json::from_str(b)?;
                let frames: Vec<String> = serde_json::from_value(v["frames"].clone())?;
                c.exception(a, v["message"].as_str().unwrap_or(""), &frames)
                    .map(|_| ())
            }
            _ => bail!("operation"),
        }
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(_)) => 1,
        Err(_) => 2,
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shnir_shutdown(client: *mut Client) {
    if !client.is_null() {
        let _ = catch_unwind(|| unsafe { drop(Box::from_raw(client)) });
    }
}
