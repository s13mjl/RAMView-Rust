use super::*;

impl RamViewApp {
    pub(super) fn init_services(&mut self) {
        let ram_monitor = Arc::new(RAMMonitor::new());
        let process_monitor = Arc::new(ProcessMonitor::new(IconExtractor::new()));
        let terminator = self.terminator.clone();

        self.api_server = Some(LocalApiServer::start(
            ram_monitor.clone(),
            process_monitor.clone(),
            terminator.clone(),
            self.snapshot_cache.clone(),
            self.api_policy.clone(),
        ));

        let waker: Arc<dyn Fn() + Send + Sync> = {
            let handle = self.hwnd.0 as isize;
            Arc::new(move || unsafe {
                let _ = PostMessageW(
                    HWND(handle as *mut core::ffi::c_void),
                    MSG_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            })
        };

        let config = self.poll_config();
        self.worker = Some(PollWorker::start(
            ram_monitor,
            process_monitor,
            self.settings.current_settings().refresh_interval_ms,
            config,
            self.snapshot_cache.clone(),
            waker.clone(),
        ));

        self.shell = Some(ShellService::start(
            "RAM View — Live System Memory",
            &self.settings.current_settings().global_hotkey,
            self.vm.language,
            waker,
        ));

        self.report_startup_warnings();
    }

    /// Surfaces hotkey / API port failures that used to be swallowed silently.
    pub(super) fn report_startup_warnings(&self) {
        let mut warnings: Vec<String> = Vec::new();
        let language = self.vm.language;

        if let Some(shell) = &self.shell {
            if !shell.hotkey_registered() {
                let chord = self.settings.current_settings().global_hotkey.clone();
                warnings.push(match language {
                    Language::Chinese => format!(
                        "全局热键 {chord} 已被其它程序占用，热键暂不可用（可用托盘菜单操作）。"
                    ),
                    Language::English => format!(
                        "Global hotkey {chord} is already in use by another app; the hotkey is disabled."
                    ),
                });
            }
        }

        let api_enabled = self.settings.current_settings().local_api_enabled;
        if let Some(server) = &self.api_server {
            if api_enabled && server.bound_addresses().is_empty() {
                let port = server.port();
                warnings.push(match language {
                    Language::Chinese => format!(
                        "本地 API 端口 {port} 绑定失败（可能被其它程序占用），本地 API 不可用。"
                    ),
                    Language::English => format!(
                        "Local API port {port} could not be bound; the local API is unavailable."
                    ),
                });
            }
        }

        if !warnings.is_empty() {
            if let Some(shell) = &self.shell {
                shell.show_balloon(
                    tr(language, "RAM View — Startup Notice", "RAM View — 启动提示"),
                    &warnings.join(" "),
                );
            }
        }
    }

    pub(super) fn poll_config(&self) -> PollConfig {
        PollConfig {
            is_grouped: self.vm.is_grouped,
            show_system_processes: self.settings.current_settings().show_system_processes,
            filter_preset: self.vm.filter_preset.clone(),
            settings: self.settings.current_settings().clone(),
        }
    }

    pub(super) fn trigger_poll(&self) {
        if let Some(worker) = &self.worker {
            worker.trigger(self.poll_config());
        }
    }

    pub(super) fn shutdown(&mut self) {
        self.persist_window_state();
        if let Some(mut shell) = self.shell.take() {
            shell.shutdown();
        }
        if let Some(mut worker) = self.worker.take() {
            worker.shutdown();
        }
        self.api_server.take();
    }

    pub(super) fn client_size(&self) -> (i32, i32) {
        unsafe {
            let mut client = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut client);
            (client.right, client.bottom)
        }
    }

    pub(super) fn recalc_layout(&mut self) {
        let (width, height) = self.client_size();
        if width <= 0 || height <= 0 {
            return;
        }
        let compact = self.vm.app_mode == APP_MODE_COMPACT_STRIP;
        let layout = layout::compute(width, height, self.scale, compact, self.vm.click_through);
        let center_width = (layout.center.right - layout.center.left) as f64 / self.scale as f64;
        let center_height = (layout.center.bottom - layout.center.top) as f64 / self.scale as f64;

        if center_width > 20.0 && center_height > 20.0 {
            self.vm.canvas_width = center_width;
            self.vm.canvas_height = center_height;
        }

        self.vm
            .recalculate_treemap_layout(self.settings.current_settings());
        self.treemap.sync(&self.vm.treemap_items, self.now());
        self.invalidate();
    }

    pub(super) fn apply_polled(&mut self, polled: Polled) {
        let shared = polled.shared;
        self.vm.snapshot = Some(shared.snapshot.clone());
        self.vm.memory_history = shared.history.clone();
        self.vm.processes = shared.processes.clone();
        self.vm.visual_state = shared.visual_state;

        // Edge-triggered tray balloons for High / Critical thresholds.
        let settings = self.settings.current_settings().clone();
        if settings.memory_alerts_enabled {
            let percentage = shared.snapshot.system_memory_usage_percentage();
            let event = self.alerts.update(
                percentage,
                settings.high_memory_threshold_percent,
                settings.critical_memory_threshold_percent,
                Instant::now(),
            );
            if let Some(event) = event {
                self.announce_alert(&event, percentage, shared.processes.as_slice());
            }
        } else {
            self.alerts.reset();
        }

        self.recalc_layout();
        self.update_tray_tooltip();
    }

    pub(super) fn announce_alert(
        &self,
        event: &AlertEvent,
        percentage: f64,
        processes: &[ProcessMemoryInfo],
    ) {
        let Some(shell) = &self.shell else {
            return;
        };
        let language = self.vm.language;
        let level = match event {
            AlertEvent::Escalated(level) | AlertEvent::Recovered(level) => *level,
        };
        let level_label = match (language, level) {
            (Language::Chinese, SystemMemoryVisualState::Critical) => "严重",
            (Language::Chinese, _) => "偏高",
            (Language::English, SystemMemoryVisualState::Critical) => "Critical",
            (Language::English, _) => "High",
        };
        let title = match language {
            Language::Chinese => format!("RAM View — 内存占用{level_label}"),
            Language::English => format!("RAM View — Memory {level_label}"),
        };
        let message = match event {
            AlertEvent::Escalated(_) => {
                let largest = processes.iter().max_by_key(|process| process.working_set64);
                let process_text = match largest {
                    Some(process) => match language {
                        Language::Chinese => {
                            format!("{}（{}）", process.process_name, process.formatted_memory())
                        }
                        Language::English => {
                            format!("{} ({})", process.process_name, process.formatted_memory())
                        }
                    },
                    None => "-".to_string(),
                };
                match language {
                    Language::Chinese => format!(
                        "内存占用已达 {:.0}%，当前最大进程：{}",
                        percentage, process_text
                    ),
                    Language::English => format!(
                        "Memory usage reached {:.0}%. Largest process: {}",
                        percentage, process_text
                    ),
                }
            }
            AlertEvent::Recovered(_) => match language {
                Language::Chinese => {
                    format!(
                        "内存占用已回落至 {:.0}%，{level_label}告警解除。",
                        percentage
                    )
                }
                Language::English => format!(
                    "Memory usage dropped to {:.0}%; the {level_label} alert is cleared.",
                    percentage
                ),
            },
        };
        shell.show_balloon(&title, &message);
    }

    pub(super) fn update_tray_tooltip(&self) {
        let Some(snapshot) = &self.vm.snapshot else {
            return;
        };
        let level_prefix = match (self.vm.language, self.vm.visual_state) {
            (Language::Chinese, SystemMemoryVisualState::Critical) => "严重 · ",
            (Language::Chinese, SystemMemoryVisualState::High) => "偏高 · ",
            (Language::English, SystemMemoryVisualState::Critical) => "CRITICAL · ",
            (Language::English, SystemMemoryVisualState::High) => "HIGH · ",
            _ => "",
        };
        let tooltip = format!(
            "RAM View: {}{} / {} ({:.0}%)",
            level_prefix,
            snapshot.formatted_used(),
            snapshot.formatted_total(),
            snapshot.system_memory_usage_percentage()
        );
        if let Some(shell) = &self.shell {
            shell.update_tooltip(&tooltip);
        }
    }

    pub(super) fn drain_events(&mut self) {
        let mut polled = Vec::new();
        if let Some(worker) = &self.worker {
            while let Some(item) = worker.try_recv() {
                polled.push(item);
            }
        }
        for item in polled {
            self.apply_polled(item);
        }

        let mut events = Vec::new();
        if let Some(shell) = &self.shell {
            while let Some(event) = shell.try_recv() {
                events.push(event);
            }
        }
        for event in events {
            self.handle_shell_event(event);
        }

        let mut results = Vec::new();
        while let Ok(result) = self.terminate_rx.try_recv() {
            results.push(result);
        }
        for result in results {
            if result.success {
                self.vm.status_message = format!(
                    "{} {}",
                    tr(self.vm.language, "Terminated", "已结束"),
                    result.process_name
                );
                self.vm.selected_process = None;
                self.trigger_poll();
            } else {
                let message = match self.vm.language {
                    Language::Chinese => {
                        format!("无法结束 {}，可能权限不足。", result.process_name)
                    }
                    Language::English => format!(
                        "Could not terminate {}. You may lack sufficient privileges.",
                        result.process_name
                    ),
                };
                self.alert(
                    tr(self.vm.language, "Termination Failed", "结束进程失败"),
                    &message,
                );
            }
            self.invalidate();
        }
    }

    pub(super) fn handle_shell_event(&mut self, event: ShellEvent) {
        match event {
            ShellEvent::ToggleShowHide => {
                if self.window_hidden || !unsafe { IsWindowVisible(self.hwnd).as_bool() } {
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_SHOW);
                        let _ = SetForegroundWindow(self.hwnd);
                    }
                    self.window_hidden = false;
                } else if unsafe { IsIconic(self.hwnd).as_bool() } {
                    unsafe {
                        let _ = ShowWindow(self.hwnd, SW_RESTORE);
                        let _ = SetForegroundWindow(self.hwnd);
                    }
                } else {
                    self.hide_window();
                }
            }
            ShellEvent::ToggleCompact => {
                self.vm.toggle_mode();
                self.resize_for_mode();
            }
            ShellEvent::ToggleGhost => {
                self.vm.toggle_click_through();
                self.apply_click_through();
                self.recalc_layout();
            }
            ShellEvent::OpenSettings => self.open_settings(),
            ShellEvent::Refresh => self.trigger_poll(),
            ShellEvent::CopyDiagnostics => {
                let text = ramview_platform::diag::export_text();
                ramview_platform::clipboard::set_text(self.hwnd, &text);
                self.vm.status_message = match self.vm.language {
                    Language::Chinese => "已复制诊断信息到剪贴板".to_string(),
                    Language::English => "Copied diagnostics to clipboard".to_string(),
                };
                if let Some(shell) = &self.shell {
                    shell.show_balloon(
                        tr(
                            self.vm.language,
                            "RAM View — Diagnostics",
                            "RAM View — 诊断信息",
                        ),
                        tr(
                            self.vm.language,
                            "Recent failures were copied to the clipboard.",
                            "最近的失败记录已复制到剪贴板。",
                        ),
                    );
                }
            }
            ShellEvent::Exit => {
                self.exiting = true;
                self.shutdown();
                unsafe {
                    let _ = ramview_platform::win!("DestroyWindow", DestroyWindow(self.hwnd));
                }
            }
        }
        self.invalidate();
    }
}
