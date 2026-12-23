use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::TimeZone;
use ramview_core::models::ProcessMemoryInfo;
use ramview_core::process_filter::{
    apply_filter, assign_percentages_and_icons, group_processes, is_system_process,
    sort_by_working_set_desc,
};
use ramview_core::process_name::normalize_process_name;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

use crate::icon_extractor::IconExtractor;
use crate::responding::{main_windows_by_pid, window_responding};

/// Reads the process private commit bytes (PrivateUsage). Returns 0 when the
/// process cannot be opened (protected / elevated / already exited).
fn private_bytes_for_pid(pid: u32) -> i64 {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return 0;
        };
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let result = GetProcessMemoryInfo(
            handle,
            &mut counters as *mut PROCESS_MEMORY_COUNTERS_EX as *mut PROCESS_MEMORY_COUNTERS,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        let _ = CloseHandle(handle);
        if result.is_ok() {
            counters.PrivateUsage as i64
        } else {
            0
        }
    }
}

/// Resilient process monitoring service: enumerates processes, aggregates Working Set
/// memory, filters/groups, and attaches icons for the visible top items.
pub struct ProcessMonitor {
    icon_extractor: IconExtractor,
    /// Kept between polls so sysinfo only refreshes working set and fetches each
    /// executable path once instead of rebuilding the whole snapshot every cycle.
    system: Mutex<System>,
}

impl ProcessMonitor {
    pub fn new(icon_extractor: IconExtractor) -> Self {
        Self {
            icon_extractor,
            system: Mutex::new(System::new()),
        }
    }

    pub fn icon_extractor(&self) -> &IconExtractor {
        &self.icon_extractor
    }

    pub fn get_processes(
        &self,
        group_processes_flag: bool,
        show_system_processes: bool,
        filter_preset: &str,
    ) -> Vec<ProcessMemoryInfo> {
        let mut system = match self.system.lock() {
            Ok(system) => system,
            Err(_) => return Vec::new(),
        };
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_memory()
                .with_exe(UpdateKind::OnlyIfNotSet),
        );

        // One window scan per cycle instead of one EnumWindows per process.
        let main_windows = main_windows_by_pid();

        // Enumerate in PID order for deterministic results (Process.GetProcesses order).
        let mut pids: Vec<Pid> = system.processes().keys().copied().collect();
        pids.sort_by_key(|pid| pid.as_u32());

        let mut collected: Vec<ProcessMemoryInfo> = Vec::with_capacity(pids.len());

        for pid in pids {
            let Some(process) = system.process(pid) else {
                continue;
            };

            let process_id = pid.as_u32();
            let working_set = process.memory() as i64;
            if working_set <= 0 {
                continue;
            }

            let process_name = normalize_process_name(process_id, process.name());
            if process_name.is_empty() {
                continue;
            }

            let system_process = is_system_process(process_id, &process_name);
            if !show_system_processes && system_process {
                continue;
            }

            // Each field is probed independently: failures never abort the cycle (§22).
            let is_responding = match main_windows.get(&process_id) {
                Some(hwnd) => window_responding(*hwnd),
                None => true,
            };

            let executable_path = process
                .exe()
                .and_then(|path| path.to_str())
                .map(|s| s.to_string());

            let start_time = {
                let seconds = process.start_time();
                if seconds > 0 {
                    chrono::Local.timestamp_opt(seconds as i64, 0).single()
                } else {
                    None
                }
            };

            let mut info = ProcessMemoryInfo::new(process_id, process_name, working_set);
            info.private_bytes = private_bytes_for_pid(process_id);
            info.executable_path = executable_path;
            info.is_responding = is_responding;
            info.start_time = start_time;
            info.instance_count = 1;
            collected.push(info);
        }

        // Apply Process Grouping (§11)
        let mut result_list = if group_processes_flag {
            group_processes(collected)
        } else {
            collected
        };

        // Apply Filter Presets (§13)
        result_list = apply_filter(result_list, filter_preset);

        // Sort descending by WorkingSet64
        sort_by_working_set_desc(&mut result_list);

        // Compute totalTrackedMemory (§6) and assign percentages & icons
        assign_percentages_and_icons(&mut result_list, |item| {
            self.icon_extractor
                .get_icon_png(item.executable_path.as_deref(), &item.process_name)
        });

        result_list
    }
}

/// Resolves a live process name for the local API kill endpoint.
pub fn process_name_for_pid(pid: u32) -> Option<String> {
    let mut system = System::new();
    system.refresh_processes(ProcessesToUpdate::All, true);
    system
        .process(Pid::from_u32(pid))
        .map(|process| normalize_process_name(pid, process.name()))
}

/// Simple wall-clock throttle helper used by the app's tray tooltip updates (§16).
#[derive(Debug)]
pub struct Throttle {
    interval: Duration,
    last: Option<Instant>,
}

impl Default for Throttle {
    fn default() -> Self {
        Self {
            interval: Duration::from_millis(500),
            last: None,
        }
    }
}

impl Throttle {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: None,
        }
    }

    pub fn ready(&mut self) -> bool {
        let now = Instant::now();
        match self.last {
            Some(last) if now.duration_since(last) < self.interval => false,
            _ => {
                self.last = Some(now);
                true
            }
        }
    }
}
