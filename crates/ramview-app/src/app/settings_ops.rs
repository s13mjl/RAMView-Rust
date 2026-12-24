use super::window_host::settings_window_title;
use super::*;

impl RamViewApp {
    pub(super) fn apply_search(&mut self) {
        let text = self.search.text.clone();
        if text == self.vm.search_text {
            return;
        }
        self.vm.search_text = text;
        self.vm.apply_search_filter_highlighting();
        self.treemap.sync(&self.vm.treemap_items, self.now());
        self.invalidate();
    }

    pub(super) fn copy_search(&self) {
        let text = self
            .search
            .selected_text()
            .map(|value| value.to_string())
            .unwrap_or_else(|| self.search.text.clone());
        if !text.is_empty() {
            ramview_platform::clipboard::set_text(self.hwnd, &text);
        }
    }

    pub(super) fn position_ime(&self) {
        if self.hwnd.is_invalid() {
            return;
        }
        let Some(box_rect) = self.search.box_rect else {
            return;
        };

        unsafe {
            let mut point = POINT {
                x: self.search.caret_x,
                y: (box_rect.top + box_rect.bottom) / 2,
            };
            let _ = ClientToScreen(self.hwnd, &mut point);

            let context = ImmGetContext(self.hwnd);
            if !context.is_invalid() {
                let form = COMPOSITIONFORM {
                    dwStyle: CFS_POINT,
                    ptCurrentPos: point,
                    rcArea: RECT::default(),
                };
                let _ = ImmSetCompositionWindow(context, &form);
                let _ = ImmReleaseContext(self.hwnd, context);
            }
        }
    }

    pub(super) fn ime_string(&self, index: IME_COMPOSITION_STRING) -> String {
        unsafe {
            let context = ImmGetContext(self.hwnd);
            if context.is_invalid() {
                return String::new();
            }

            let bytes = ImmGetCompositionStringW(context, index, None, 0);
            let mut text = String::new();
            if bytes > 0 {
                let mut buffer = vec![0u16; bytes as usize / 2];
                let copied = ImmGetCompositionStringW(
                    context,
                    index,
                    Some(buffer.as_mut_ptr() as *mut core::ffi::c_void),
                    bytes as u32,
                );
                if copied > 0 {
                    text = String::from_utf16_lossy(&buffer[..copied as usize / 2]);
                }
            }

            let _ = ImmReleaseContext(self.hwnd, context);
            text
        }
    }

    pub(super) fn open_support(&mut self) {
        self.search.focused = false;
        self.close_settings();
        self.invalidate();
        self.support_show_qr = false;
        self.support_surface = None;
        self.support_hover = None;
        self.support_pressed = None;

        if self.support_hwnd.is_invalid() {
            unsafe {
                let instance = GetModuleHandleW(None)
                    .map(|module| windows::Win32::Foundation::HINSTANCE(module.0))
                    .unwrap_or_default();
                if let Some(hwnd) = self.create_support_window(instance) {
                    self.support_hwnd = hwnd;
                }
            }
        }

        if !self.support_hwnd.is_invalid() {
            unsafe {
                let _ = ShowWindow(self.support_hwnd, SW_SHOW);
                let _ = SetForegroundWindow(self.support_hwnd);
                let _ = InvalidateRect(self.support_hwnd, None, false);
            }
        }
    }

    pub(super) fn close_support(&mut self) {
        if !self.support_hwnd.is_invalid() {
            unsafe {
                let _ = ShowWindow(self.support_hwnd, SW_HIDE);
            }
        }
        self.support_hover = None;
        self.support_pressed = None;
        self.support_show_qr = false;
    }

    pub(super) fn open_settings(&mut self) {
        self.search.focused = false;
        self.close_support();
        self.invalidate();
        self.settings_language_backup = self.vm.language;
        self.settings_form = SettingsForm::from_settings(
            self.settings.current_settings(),
            StartupManager::is_startup_enabled(),
            self.vm.language,
        );
        self.settings_interval.text =
            settings_window::format_seconds(self.settings_form.refresh_seconds);
        self.settings_interval.caret = self.settings_interval.text.len();
        self.settings_interval.anchor = None;
        self.settings_interval.focused = false;
        self.settings_high.text = format!("{:.0}", self.settings_form.high_threshold);
        self.settings_high.caret = self.settings_high.text.len();
        self.settings_high.anchor = None;
        self.settings_high.focused = false;
        self.settings_critical.text = format!("{:.0}", self.settings_form.critical_threshold);
        self.settings_critical.caret = self.settings_critical.text.len();
        self.settings_critical.anchor = None;
        self.settings_critical.focused = false;
        self.sponsor_popup = false;
        self.settings_scroll = 0;
        self.settings_scroll_accum = 0.0;
        self.settings_surface = None;

        if self.settings_hwnd.is_invalid() {
            unsafe {
                let instance = GetModuleHandleW(None)
                    .map(|module| windows::Win32::Foundation::HINSTANCE(module.0))
                    .unwrap_or_default();
                if let Some(hwnd) = self.create_settings_window(instance) {
                    self.settings_hwnd = hwnd;
                }
            }
        }

        if !self.settings_hwnd.is_invalid() {
            unsafe {
                let _ = ShowWindow(self.settings_hwnd, SW_SHOW);
                let _ = SetForegroundWindow(self.settings_hwnd);
                let _ = InvalidateRect(self.settings_hwnd, None, false);
            }
        }
    }

    pub(super) fn close_settings(&mut self) {
        if !self.settings_hwnd.is_invalid() {
            unsafe {
                let _ = ShowWindow(self.settings_hwnd, SW_HIDE);
            }
        }
        self.settings_drag = None;
        self.settings_pressed = None;
        self.settings_interval.focused = false;
        self.settings_high.focused = false;
        self.settings_critical.focused = false;
        self.sponsor_popup = false;
    }

    /// Clamps the typed poll interval to 0.1-600 seconds and normalizes the text.
    pub(super) fn commit_interval(&mut self) {
        let value = self
            .settings_interval
            .text
            .parse::<f64>()
            .ok()
            .map(|seconds| (seconds * 10.0).round() / 10.0)
            .unwrap_or(self.settings_form.refresh_seconds)
            .clamp(0.1, 600.0);
        self.settings_form.refresh_seconds = value;
        self.settings_interval.text = settings_window::format_seconds(value);
        self.settings_interval.caret = self.settings_interval.text.len();
        self.settings_interval.anchor = None;
    }

    /// Applies typed digits immediately, capping the value at 600 seconds.
    pub(super) fn interval_changed(&mut self) {
        if let Ok(value) = self.settings_interval.text.parse::<f64>() {
            if value > 600.0 {
                self.settings_interval.text = "600".to_string();
                self.settings_interval.caret = 3;
                self.settings_interval.anchor = None;
            }
            self.settings_form.refresh_seconds = value.clamp(0.1, 600.0);
        }
    }

    fn commit_threshold_field(&mut self, high: bool) {
        let (field, current, min, max) = if high {
            (
                &mut self.settings_high,
                self.settings_form.high_threshold,
                1.0,
                99.0,
            )
        } else {
            (
                &mut self.settings_critical,
                self.settings_form.critical_threshold,
                2.0,
                100.0,
            )
        };
        let value = field
            .text
            .parse::<f64>()
            .ok()
            .map(|value| value.round())
            .unwrap_or(current)
            .clamp(min, max);
        field.text = format!("{value:.0}");
        field.caret = field.text.len();
        field.anchor = None;
        if high {
            self.settings_form.high_threshold = value;
        } else {
            self.settings_form.critical_threshold = value;
        }
    }

    /// Index of the focused numeric settings field: 0 interval, 1 high, 2 critical.
    pub(super) fn active_numeric_field(&self) -> Option<u8> {
        if self.settings_interval.focused {
            Some(0)
        } else if self.settings_high.focused {
            Some(1)
        } else if self.settings_critical.focused {
            Some(2)
        } else {
            None
        }
    }

    pub(super) fn focus_numeric_field(&mut self, index: u8) {
        match index {
            0 => {
                self.settings_interval.focused = true;
                self.settings_interval.anchor = None;
                self.settings_interval.caret = self.settings_interval.text.len();
                self.settings_high.focused = false;
                self.settings_critical.focused = false;
            }
            1 => {
                self.settings_high.focused = true;
                self.settings_high.anchor = None;
                self.settings_high.caret = self.settings_high.text.len();
                self.settings_interval.focused = false;
                self.settings_critical.focused = false;
            }
            _ => {
                self.settings_critical.focused = true;
                self.settings_critical.anchor = None;
                self.settings_critical.caret = self.settings_critical.text.len();
                self.settings_interval.focused = false;
                self.settings_high.focused = false;
            }
        }
    }

    pub(super) fn clear_numeric_focus(&mut self) {
        self.settings_interval.focused = false;
        self.settings_high.focused = false;
        self.settings_critical.focused = false;
    }

    pub(super) fn commit_numeric_field(&mut self, index: u8) {
        match index {
            0 => self.commit_interval(),
            1 => self.commit_threshold_field(true),
            _ => self.commit_threshold_field(false),
        }
    }

    pub(super) fn numeric_field_changed(&mut self, index: u8) {
        match index {
            0 => self.interval_changed(),
            1 => {
                if let Ok(value) = self.settings_high.text.parse::<f64>() {
                    self.settings_form.high_threshold = value.clamp(1.0, 99.0);
                }
            }
            _ => {
                if let Ok(value) = self.settings_critical.text.parse::<f64>() {
                    self.settings_form.critical_threshold = value.clamp(2.0, 100.0);
                }
            }
        }
    }

    /// Applies a UI language immediately: status text, tray menu, and a repaint.
    pub(super) fn set_language(&mut self, language: Language) {
        self.settings_form.language = language;
        if self.vm.language == language {
            return;
        }

        let was_ready = self.vm.status_message == tr(self.vm.language, "Ready", "就绪");
        self.vm.language = language;
        if was_ready {
            self.vm.status_message = tr(language, "Ready", "就绪").to_string();
        }
        if let Some(shell) = &self.shell {
            shell.set_language(language);
        }

        self.invalidate();
        if !self.settings_hwnd.is_invalid() {
            unsafe {
                let title = native_wide(&settings_window_title(language));
                let _ = SetWindowTextW(self.settings_hwnd, PCWSTR::from_raw(title.as_ptr()));
                let _ = InvalidateRect(self.settings_hwnd, None, false);
            }
        }
    }

    /// Drops the language previewed in the settings window and closes it.
    pub(super) fn cancel_settings(&mut self) {
        let backup = self.settings_language_backup;
        self.set_language(backup);
        self.close_settings();
    }

    pub(super) fn save_settings(&mut self) {
        self.commit_interval();
        self.commit_threshold_field(true);
        self.commit_threshold_field(false);
        let form = self.settings_form.clone();
        let mut settings = self.settings.current_settings().clone();

        let mut high = form.high_threshold.clamp(1.0, 99.0).round();
        let mut critical = form.critical_threshold.clamp(2.0, 100.0).round();
        if critical <= high {
            critical = (high + 1.0).min(100.0);
            if critical <= high {
                high = (critical - 1.0).max(1.0);
            }
        }
        settings.high_memory_threshold_percent = high;
        settings.critical_memory_threshold_percent = critical;
        settings.memory_alerts_enabled = form.memory_alerts;

        settings.refresh_interval_ms =
            (form.refresh_seconds.clamp(0.1, 600.0) * 1000.0).round() as i32;
        settings.window_opacity = form.window_opacity;
        settings.anti_dominance_max_area_share = form.anti_dominance;
        settings.always_on_top = form.always_on_top;
        settings.click_through = form.click_through;
        settings.lock_position = form.lock_position;
        settings.is_grouped = form.is_grouped;
        settings.show_system_processes = form.show_system;
        settings.start_with_windows = form.start_with_windows;
        settings.language = form.language;

        self.vm.window_opacity = settings.window_opacity;
        self.vm.always_on_top = settings.always_on_top;
        self.vm.click_through = settings.click_through;
        self.vm.lock_position = settings.lock_position;
        self.vm.is_grouped = settings.is_grouped;
        self.sync_settings_from_window(&mut settings);
        settings.language = form.language;

        StartupManager::set_startup(settings.start_with_windows);
        if let Ok(mut policy) = self.api_policy.lock() {
            *policy = ApiPolicy::from_settings(&settings);
        }
        let saved = self.settings.save_settings(settings.clone());

        // Thresholds or the alert switch may have changed: re-evaluate from Normal.
        self.alerts.reset();
        self.set_language(form.language);

        self.update_layered_alpha(self.hwnd);
        self.apply_topmost();
        self.apply_click_through();
        self.trigger_poll();
        self.recalc_layout();
        self.close_settings();
        self.invalidate();
        if !saved {
            self.notify_save_failure();
        }
    }

    /// Moves the keyboard focus ring across the treemap boxes (wraps around).
    pub(super) fn move_keyboard_box(&mut self, delta: i32) {
        let count = self.vm.treemap_items.len();
        if count == 0 {
            self.keyboard_box = None;
            self.invalidate();
            return;
        }
        let next = match self.keyboard_box {
            Some(index) => (index as i32 + delta).rem_euclid(count as i32) as usize,
            None => {
                if delta >= 0 {
                    0
                } else {
                    count - 1
                }
            }
        };
        self.keyboard_box = Some(next);
        self.invalidate();
    }

    /// Opens the detail dialog for the tile selected with the keyboard.
    pub(super) fn open_keyboard_selection(&mut self) {
        if let Some(index) = self.keyboard_box {
            if let Some(rect) = self.vm.treemap_items.get(index) {
                self.vm.selected_process = Some(rect.process.clone());
                self.keyboard_box = None;
                self.invalidate();
            }
        }
    }

    pub(super) fn activate(&mut self, id: HitId) {
        match id {
            HitId::ToggleMode => {
                self.vm.toggle_mode();
                self.resize_for_mode();
            }
            HitId::Settings => self.open_settings(),
            HitId::Coffee => self.open_support(),
            HitId::Minimize => unsafe {
                let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            HitId::Maximize => unsafe {
                if IsZoomed(self.hwnd).as_bool() {
                    let _ = ShowWindow(self.hwnd, SW_RESTORE);
                } else {
                    let _ = ShowWindow(self.hwnd, SW_MAXIMIZE);
                }
            },
            HitId::CloseWindow => self.hide_window(),
            HitId::Chip(preset) => {
                if self.vm.filter_preset != preset {
                    self.vm.filter_preset = preset.to_string();
                    self.trigger_poll();
                }
            }
            HitId::ToggleGroup => {
                self.vm.toggle_group();
                self.trigger_poll();
            }
            HitId::TogglePin => {
                self.vm.toggle_always_on_top();
                self.apply_topmost();
            }
            HitId::ToggleGhost => {
                self.vm.toggle_click_through();
                self.apply_click_through();
                self.recalc_layout();
            }
            HitId::ToggleLock => {
                self.vm.toggle_lock_position();
            }
            HitId::Box(key) => {
                if let Some(process) = self
                    .vm
                    .processes
                    .iter()
                    .find(|process| key_for(process) == key)
                {
                    self.vm.selected_process = Some(process.clone());
                }
            }
            HitId::StripItem(pid) => {
                if let Some(process) = self
                    .vm
                    .processes
                    .iter()
                    .find(|process| process.process_id == pid)
                {
                    self.vm.selected_process = Some(process.clone());
                }
            }
            HitId::ModalClose | HitId::Blocked => {
                // Close button or a click on the empty/dimmed area around the card.
                self.vm.selected_process = None;
            }
            HitId::ModalCard => {}
            HitId::ModalCopy => {
                if let Some(text) = self.vm.copy_process_info_text() {
                    ramview_platform::clipboard::set_text(self.hwnd, &text);
                    if let Some(process) = &self.vm.selected_process {
                        self.vm.status_message = match self.vm.language {
                            Language::Chinese => {
                                format!("已将 {} 的信息复制到剪贴板", process.process_name)
                            }
                            Language::English => {
                                format!("Copied {} info to clipboard", process.process_name)
                            }
                        };
                    }
                }
            }
            HitId::ModalOpen => {
                if let Some(process) = &self.vm.selected_process {
                    if let Some(path) = &process.executable_path {
                        if std::path::Path::new(path).is_file() {
                            window::open_file_location(path);
                        }
                    }
                }
            }
            HitId::ModalEnd => {
                if let Some(process) = self.vm.selected_process.clone() {
                    self.request_terminate(process);
                }
            }
            _ => {}
        }

        self.invalidate();
    }

    pub(super) fn request_terminate(&mut self, process: ProcessMemoryInfo) {
        let language = self.vm.language;
        if let Err(reason) = self
            .terminator
            .can_terminate(process.process_id, &process.process_name)
        {
            let message = match language {
                Language::Chinese => format!(
                    "无法结束 '{}' (PID {})：这是受保护的 Windows 核心进程，结束它会导致系统崩溃或不稳定。",
                    process.process_name, process.process_id
                ),
                Language::English => reason,
            };
            self.alert(
                tr(language, "Protected System Process", "受保护的系统进程"),
                &message,
            );
            return;
        }

        let message = match language {
            Language::Chinese => format!(
                "确定要结束进程 '{}' (PID: {}) 吗？",
                process.process_name, process.process_id
            ),
            Language::English => format!(
                "Are you sure you want to end process '{}' (PID: {})?",
                process.process_name, process.process_id
            ),
        };
        let message = native_wide(&message);
        let title = native_wide(tr(language, "End Process Confirmation", "结束进程确认"));

        let answer = unsafe {
            MessageBoxW(
                self.hwnd,
                PCWSTR::from_raw(message.as_ptr()),
                PCWSTR::from_raw(title.as_ptr()),
                MB_YESNO | MB_ICONWARNING,
            )
        };
        if answer != IDYES {
            return;
        }

        let terminator = self.terminator.clone();
        let tx = self.terminate_tx.clone();
        let handle = self.hwnd.0 as isize;
        let pid = process.process_id;
        let name = process.process_name.clone();

        std::thread::spawn(move || {
            let success = terminator.terminate_process(pid);
            let _ = tx.send(TerminateResult {
                process_name: name,
                success,
            });
            unsafe {
                let _ = PostMessageW(
                    HWND(handle as *mut core::ffi::c_void),
                    MSG_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });
    }

    pub(super) fn alert(&self, title: &str, message: &str) {
        let message = native_wide(message);
        let title = native_wide(title);
        unsafe {
            MessageBoxW(
                self.hwnd,
                PCWSTR::from_raw(message.as_ptr()),
                PCWSTR::from_raw(title.as_ptr()),
                MB_OK | MB_ICONINFORMATION,
            );
        }
    }

    pub(super) fn settings_set_slider(&mut self, index: u8, x: i32) {
        settings_window::set_slider_from_x(self, index, x);
    }

    pub(super) fn activate_support(&mut self, id: HitId) {
        match id {
            HitId::SupportClose => {
                self.close_support();
                return;
            }
            HitId::SupportOriginal => {
                window::open_url("https://buymeacoffee.com/ahmadhassan806");
            }
            HitId::SupportAuthor => self.support_show_qr = true,
            HitId::SupportBack => self.support_show_qr = false,
            _ => {}
        }
        if !self.support_hwnd.is_invalid() {
            unsafe {
                let _ = InvalidateRect(self.support_hwnd, None, false);
            }
        }
    }

    pub(super) fn activate_settings(&mut self, id: HitId) {
        match id {
            HitId::SettingsClose | HitId::SettingsCancel => self.cancel_settings(),
            HitId::SettingsSave => self.save_settings(),
            HitId::SettingsCoffee => window::open_url("https://buymeacoffee.com/ahmadhassan806"),
            HitId::SettingsSponsor => self.sponsor_popup = true,
            HitId::SettingsSponsorClose | HitId::SettingsSponsorBackdrop => {
                self.sponsor_popup = false;
            }
            HitId::SettingsSponsorCard => {}
            HitId::SettingsCheck(index) => settings_window::toggle_check(self, index),
            HitId::SettingsLanguage(index) => {
                let language = if index == 0 {
                    Language::Chinese
                } else {
                    Language::English
                };
                self.set_language(language);
            }
            _ => {}
        }
        if !self.settings_hwnd.is_invalid() {
            unsafe {
                let _ = InvalidateRect(self.settings_hwnd, None, false);
            }
        }
    }
}
