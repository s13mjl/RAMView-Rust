use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ramview_core::metrics::SystemMetricsProvider;
use ramview_core::models::AppSettings;
use ramview_platform::api_server::{publish_snapshot, SharedSnapshot, SnapshotCache};
use ramview_platform::process_monitor::ProcessMonitor;
use ramview_platform::ram_monitor::RAMMonitor;

/// Number of system memory usage samples kept for the HUD trend line / API history.
pub const HISTORY_CAPACITY: usize = 120;

/// Snapshot of the settings the polling cycle reads, exactly like
/// MainViewModel.PollAsync reading _settingsService.CurrentSettings.
#[derive(Clone)]
pub struct PollConfig {
    pub is_grouped: bool,
    pub show_system_processes: bool,
    pub filter_preset: String,
    pub settings: AppSettings,
}

/// A completed poll cycle; the HUD and the API server share the same Arc.
pub struct Polled {
    pub shared: Arc<SharedSnapshot>,
}

/// Background polling loop mirroring the System.Threading.Timer: 150ms first tick,
/// then one cycle per refresh interval, with an on-demand trigger for commands.
/// Clamps a configured poll interval to 100 ms .. 10 minutes.
pub fn clamp_refresh_ms(configured_ms: i32) -> u64 {
    configured_ms.clamp(100, 600_000) as u64
}

pub struct PollWorker {
    trigger_tx: Option<Sender<PollConfig>>,
    result_rx: Receiver<Polled>,
    handle: Option<JoinHandle<()>>,
}

impl PollWorker {
    pub fn start(
        ram_monitor: Arc<RAMMonitor>,
        process_monitor: Arc<ProcessMonitor>,
        refresh_interval_ms: i32,
        config: PollConfig,
        snapshot_cache: SnapshotCache,
        wake_ui: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let (trigger_tx, trigger_rx) = channel::<PollConfig>();
        let (result_tx, result_rx) = channel::<Polled>();

        let shared_config = Arc::new(Mutex::new(config));
        let thread_config = shared_config.clone();
        let handle = std::thread::spawn(move || {
            let mut next_poll = Instant::now() + Duration::from_millis(150);
            let mut history: VecDeque<f32> = VecDeque::with_capacity(HISTORY_CAPACITY);

            loop {
                let timeout = next_poll.saturating_duration_since(Instant::now());

                let triggered = match trigger_rx.recv_timeout(timeout) {
                    Ok(config) => {
                        if let Ok(mut guard) = thread_config.lock() {
                            *guard = config;
                        }
                        true
                    }
                    Err(RecvTimeoutError::Timeout) => true,
                    Err(RecvTimeoutError::Disconnected) => break,
                };

                if !triggered {
                    break;
                }

                if !poll_once(
                    &ram_monitor,
                    &process_monitor,
                    &thread_config,
                    &snapshot_cache,
                    &mut history,
                    &result_tx,
                    &wake_ui,
                ) {
                    break;
                }

                // The cadence comes from the latest saved settings so a changed
                // refresh interval applies without restarting the app.
                let refresh_ms = thread_config
                    .lock()
                    .map(|config| clamp_refresh_ms(config.settings.refresh_interval_ms))
                    .unwrap_or_else(|_| clamp_refresh_ms(refresh_interval_ms));
                next_poll = Instant::now() + Duration::from_millis(refresh_ms);
            }
        });

        Self {
            trigger_tx: Some(trigger_tx),
            result_rx,
            handle: Some(handle),
        }
    }

    pub fn trigger(&self, config: PollConfig) {
        if let Some(trigger_tx) = &self.trigger_tx {
            let _ = trigger_tx.send(config);
        }
    }

    pub fn try_recv(&self) -> Option<Polled> {
        match self.result_rx.try_recv() {
            Ok(polled) => Some(polled),
            Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => None,
        }
    }

    pub fn shutdown(&mut self) {
        self.trigger_tx.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PollWorker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn poll_once(
    ram_monitor: &RAMMonitor,
    process_monitor: &ProcessMonitor,
    shared_config: &Arc<Mutex<PollConfig>>,
    snapshot_cache: &SnapshotCache,
    history: &mut VecDeque<f32>,
    result_tx: &Sender<Polled>,
    wake_ui: &Arc<dyn Fn() + Send + Sync>,
) -> bool {
    let config = match shared_config.lock() {
        Ok(guard) => guard.clone(),
        Err(_) => return true,
    };

    let mut snapshot = ram_monitor.get_system_memory_snapshot();
    let process_list = process_monitor.get_processes(
        config.is_grouped,
        config.show_system_processes,
        &config.filter_preset,
    );

    let total_tracked: i64 = process_list.iter().map(|p| p.working_set64).sum();
    snapshot.total_tracked_bytes = total_tracked;
    // The UI keeps `processes` separately; avoid duplicating the list in the snapshot.
    snapshot.processes = Vec::new();

    let visual_state = SystemMetricsProvider::evaluate_state(
        snapshot.system_memory_usage_percentage(),
        &config.settings,
    );

    let usage_percentage = snapshot.system_memory_usage_percentage();
    history.push_back(usage_percentage as f32);
    while history.len() > HISTORY_CAPACITY {
        history.pop_front();
    }

    // Publish for the local API before waking the UI: /api/snapshot reads this
    // cache instead of re-enumerating processes and windows on every request.
    let mut shared = SharedSnapshot::new(snapshot, process_list, visual_state);
    shared.history = history.iter().copied().collect();
    let shared = Arc::new(shared);
    publish_snapshot(snapshot_cache, shared.clone());

    if result_tx.send(Polled { shared }).is_err() {
        return false;
    }

    wake_ui();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_interval_is_clamped_to_100ms_through_10_minutes() {
        assert_eq!(clamp_refresh_ms(0), 100);
        assert_eq!(clamp_refresh_ms(-500), 100);
        assert_eq!(clamp_refresh_ms(99), 100);
        assert_eq!(clamp_refresh_ms(100), 100);
        assert_eq!(clamp_refresh_ms(1_000), 1_000);
        assert_eq!(clamp_refresh_ms(600_000), 600_000);
        assert_eq!(clamp_refresh_ms(600_001), 600_000);
        assert_eq!(clamp_refresh_ms(i32::MAX), 600_000);
    }
}
