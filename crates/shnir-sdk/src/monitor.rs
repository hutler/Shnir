//! Optional in-process heartbeat. The game thread never does network or filesystem I/O here.
use super::*;
use std::{
    sync::{Mutex, mpsc},
    thread,
    time::Instant,
};

const WINDOW: u64 = 10_000;
const WARMUP: u64 = 60_000;
const TIMEOUT: u64 = 30_000;
const PERIOD: u64 = 2_000;

#[derive(Default)]
struct Window {
    bins: [u32; 17],
    ram: Option<u32>,
    vram: Option<u32>,
}

#[derive(Default)]
struct Samples {
    current: Window,
    previous: Option<(u64, Window)>,
    index: u64,
    paused: bool,
    last_tick: u64,
    last_pulse: u64,
    armed: bool,
    episode: Option<String>,
}
impl Samples {
    fn advance(&mut self, ms: u64) {
        let next = ms / WINDOW;
        if next > self.index {
            self.previous = Some((self.index, std::mem::take(&mut self.current)));
            self.index = next;
        }
    }
    fn frame(&mut self, ms: u64, us: u32) {
        if self.paused {
            return;
        }
        self.advance(ms);
        self.last_pulse = ms;
        self.armed = true;
        if us > 0 {
            let i = shnir_core::FRAME_MS.partition_point(|upper| upper * 1000 < us);
            self.current.bins[i] = (self.current.bins[i] + 1).min(1_000_000);
        }
    }
    fn memory(&mut self, ms: u64, ram: Option<u32>, vram: Option<u32>) {
        if self.paused {
            return;
        }
        self.advance(ms);
        self.current.ram = self.current.ram.max(ram);
        self.current.vram = self.current.vram.max(vram);
    }
    fn pause(&mut self, ms: u64, paused: bool) {
        if self.paused != paused {
            self.advance(ms);
            self.paused = paused;
            self.last_pulse = ms;
            self.armed = false;
        }
    }
    fn tick(&mut self, ms: u64) -> Option<(&'static str, String)> {
        self.advance(ms);
        // A sleeping host or a suspended debugger also stops the observer.
        let gap = ms.saturating_sub(self.last_tick);
        self.last_tick = ms;
        if self.paused || !self.armed {
            return None;
        }
        if gap > 3 * PERIOD {
            self.last_pulse = ms;
            self.armed = false;
            return None;
        }
        let late = ms.saturating_sub(self.last_pulse.max(WARMUP)) >= TIMEOUT;
        if late && self.episode.is_none() {
            let id = uid();
            self.episode = Some(id.clone());
            return Some(("hang", id));
        }
        if !late {
            return self.episode.take().map(|id| ("recovered", id));
        }
        None
    }
}

pub(super) struct Monitor {
    start: Instant,
    samples: Arc<Mutex<Samples>>,
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Client {
    /// Origin is a client declaration, separate from the server's trust decision.
    pub fn start_monitor(&self, origin: &str) -> Result<()> {
        ensure!(
            matches!(origin, "ci" | "session" | "heartbeat"),
            "invalid_origin"
        );
        ensure!(
            self.active.load(Ordering::Acquire) && self.queue.epoch()? == self.epoch,
            "consent_denied"
        );
        let session = self
            .session
            .lock()
            .map_err(|_| anyhow::anyhow!("session_busy"))?;
        let launch = session.clone().context("no_session")?;
        let mut slot = self
            .monitor
            .lock()
            .map_err(|_| anyhow::anyhow!("monitor_busy"))?;
        ensure!(slot.is_none(), "already_monitoring");
        // Do not keep the parent monitor alive through its own worker.
        let sink = Client {
            monitor: Arc::default(),
            ..self.clone()
        };
        let origin = origin.to_owned();
        let offset = launch.next_window.load(Ordering::Acquire);
        let (stop, rx) = mpsc::channel();
        let start = Instant::now();
        let samples = Arc::new(Mutex::new(Samples::default()));
        let shared = samples.clone();
        let worker = thread::Builder::new()
            .name("shnir-observer".into())
            .spawn(move || {
                loop {
                    let stopping = !matches!(
                        rx.recv_timeout(Duration::from_millis(PERIOD)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    );
                    let (episode, window) = {
                        let Ok(mut state) = shared.lock() else { break };
                        let ms = start.elapsed().as_millis() as u64;
                        let episode = if stopping {
                            state.advance(ms);
                            None
                        } else {
                            state.tick(ms)
                        };
                        (episode, state.previous.take())
                    };
                    if let Some((kind, id)) = episode
                        && sink
                            .record_extra(kind, "Heartbeat", "", &[], Some(&launch), json!(id))
                            .is_err()
                    {
                        sink.monitor_loss();
                    }
                    if origin != "heartbeat"
                        && let Some((index, w)) = window
                    {
                        let index = offset + index;
                        launch.next_window.store(index + 1, Ordering::Release);
                        let value = json!({
                            "index":index,"duration_ms":WINDOW,"origin":origin,"bins":w.bins,
                            "peak_ram_mib":w.ram,"peak_vram_mib":w.vram
                        });
                        if sink
                            .record_extra(
                                "performance",
                                "FrameWindow",
                                "",
                                &[],
                                Some(&launch),
                                value,
                            )
                            .is_err()
                        {
                            sink.monitor_loss();
                        }
                    }
                    if stopping {
                        break;
                    }
                }
            })?;
        *slot = Some(Monitor {
            start,
            samples,
            stop,
            worker: Some(worker),
        });
        Ok(())
    }
    fn monitor_loss(&self) {
        let Ok(_guard) = self.queue.guard() else {
            return;
        };
        if self.queue.epoch().ok().as_ref() != Some(&self.epoch) {
            return;
        }
        let file = self.queue.dir.join("lost");
        let lost = read(&file)
            .ok()
            .and_then(|v| v.as_u64())
            .unwrap_or_default();
        let _ = save(&file, lost.saturating_add(1).to_string().as_bytes());
    }
    fn sample(&self, update: impl FnOnce(&mut Samples, u64)) -> Result<()> {
        let slot = self
            .monitor
            .lock()
            .map_err(|_| anyhow::anyhow!("monitor_busy"))?;
        let monitor = slot.as_ref().context("monitor_off")?;
        let mut state = monitor
            .samples
            .lock()
            .map_err(|_| anyhow::anyhow!("monitor_busy"))?;
        update(&mut state, monitor.start.elapsed().as_millis() as u64);
        Ok(())
    }
    /// Pass zero for a heartbeat without a frame-time sample.
    pub fn frame_us(&self, us: u32) -> Result<()> {
        self.sample(|s, t| s.frame(t, us))
    }
    pub fn memory_mib(&self, ram: Option<u32>, vram: Option<u32>) -> Result<()> {
        ensure!(ram.max(vram) <= Some(16_777_216), "invalid_memory");
        self.sample(|s, t| s.memory(t, ram, vram))
    }
    pub fn pause_monitor(&self, pause: bool) -> Result<()> {
        self.sample(|s, t| s.pause(t, pause))
    }
    pub fn stop_monitor(&self) -> Result<()> {
        let mut slot = self
            .monitor
            .lock()
            .map_err(|_| anyhow::anyhow!("monitor_busy"))?;
        drop(slot.take());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_and_percentiles() {
        let mut s = Samples::default();
        for (i, bound) in shnir_core::FRAME_MS.iter().enumerate() {
            let mut probe = Samples::default();
            probe.frame(1, bound * 1000);
            probe.frame(2, bound * 1000 + 1);
            assert_eq!(probe.current.bins[i..i + 2], [1, 1]);
        }
        for n in 0..100 {
            s.frame(n, if n < 95 { 16_000 } else { 16_001 });
        }
        s.memory(100, Some(300), None);
        s.memory(9999, Some(200), None);
        s.frame(WINDOW, 0);
        let (index, w) = s.previous.take().unwrap();
        assert_eq!((index, w.ram, w.vram), (0, Some(300), None));
        let summary = shnir_core::frame_summary(&w.bins.map(u64::from));
        assert_eq!(summary["p50"]["through_ms"], 16);
        assert_eq!(summary["p95"]["through_ms"], 16);
        assert_eq!(summary["p99"]["through_ms"], 17);
        assert_eq!(
            shnir_core::frame_summary(&s.current.bins.map(u64::from))["p95"],
            V::Null
        );
    }
    #[test]
    fn one_episode_on_a_stalled_game_thread() {
        let mut s = Samples::default();
        s.frame(0, 0);
        for ms in (0..90_000).step_by(2000) {
            assert!(s.tick(ms).is_none());
        }
        let (kind, id) = s.tick(90_000).unwrap();
        assert_eq!(kind, "hang");
        assert!(s.tick(92_000).is_none());
        s.frame(93_000, 0);
        assert_eq!(s.tick(94_000), Some(("recovered", id)));
        assert!(s.tick(96_000).is_none());
        s.pause(96_001, true);
        for ms in (98_000..180_000).step_by(2000) {
            assert!(s.tick(ms).is_none());
        }
        s.pause(180_000, false);
        s.frame(180_001, 0);
        assert!(s.tick(300_000).is_none());
        assert!(s.tick(302_000).is_none());
    }
}
