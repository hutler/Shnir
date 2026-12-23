use shnir_sdk::Client;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let sdk = Client::init(Path::new(&args[1]), &args[2], "sample-06", true)?;
    assert!(sdk.flush(Duration::ZERO).is_err());
    sdk.tag("language", "rust")?;
    sdk.game_field("map", "map-003")?;
    sdk.game_field("rhi", "null")?;
    sdk.game_field("gpu", "unknown")?;
    sdk.breadcrumb("scene", "start")?;
    if matches!(args[3].as_str(), "clean" | "interrupted" | "crash") {
        sdk.start_session("qa")?;
        if args[3] == "clean" {
            sdk.start_monitor("heartbeat")?;
            sdk.frame_us(16667)?;
            sdk.memory_mib(Some(512), None)?;
            sdk.pause_monitor(true)?;
            sdk.pause_monitor(false)?;
            sdk.end_session()?;
            assert!(sdk.frame_us(1).is_err());
        } else if args[3] == "crash" {
            sdk.crash("SessionFault", "offline")?;
        }
        return Ok(());
    }
    if args[3] == "deny" {
        sdk.revoke()?;
        assert!(sdk.capture("Error", "ignored").is_err());
        return Ok(());
    }
    for _ in 0..9 {
        sdk.capture("SampleError", "token=private-probe")?;
    }
    let seen = Arc::new(AtomicBool::new(false));
    let observer = seen.clone();
    std::panic::set_hook(Box::new(move |_| observer.store(true, Ordering::SeqCst)));
    sdk.install_panic_hook();
    assert!(std::panic::catch_unwind(|| panic!("synthetic unwind")).is_err());
    assert!(seen.load(Ordering::SeqCst));
    sdk.shutdown()
}
