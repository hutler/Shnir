//! Offline fixture. The game loop sleeps, the observer stays alive.
use shnir_sdk::Client;
use std::{path::Path, thread::sleep, time::Duration};

fn main() -> anyhow::Result<()> {
    let root = std::env::args().nth(1).expect("private queue directory");
    let sdk = Client::init(Path::new(&root), "tide", "demo", true)?;
    sdk.game_field("map", "Entry")?;
    sdk.start_session("qa")?;
    sdk.start_monitor("session")?;
    for frame in 0..100 {
        sdk.frame_us(if frame < 95 { 16_000 } else { 16_001 })?;
    }
    sdk.memory_mib(Some(256), None)?;
    sdk.memory_mib(Some(128), None)?;
    sleep(Duration::from_secs(11));
    if std::env::args().any(|arg| arg == "--stall") {
        sleep(Duration::from_secs(84));
        sdk.frame_us(0)?;
        sleep(Duration::from_secs(4));
        sdk.pause_monitor(true)?;
        sleep(Duration::from_secs(36));
        sdk.pause_monitor(false)?;
        sdk.frame_us(0)?;
    }
    sdk.end_session()?;
    assert!(sdk.frame_us(100).is_err());
    Ok(())
}
