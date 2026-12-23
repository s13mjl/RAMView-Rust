use super::*;

impl RamViewApp {
    pub(super) unsafe fn create_main_window(
        &mut self,
        instance: windows::Win32::Foundation::HINSTANCE,
    ) -> windows::core::Result<HWND> {
        let class = native_wide(MAIN_CLASS);
        let class_name = PCWSTR::from_raw(class.as_ptr());

        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(main_wndproc),
            hInstance: instance,
            hIcon: app_icon(instance),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&window_class);

        let title = native_wide("RAM VIEW");
        let style = WS_POPUP
            | WS_THICKFRAME
            | WS_SYSMENU
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX
            | WS_CLIPCHILDREN;
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED,
            class_name,
            PCWSTR::from_raw(title.as_ptr()),
            style,
            100,
            100,
            720,
            480,
            None,
            None,
            instance,
            None,
        )?;

        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );

        self.update_layered_alpha(hwnd);
        self.dwm_rounded = try_round_window(hwnd);
        if self.dwm_rounded {
            // A region set during window creation would clip every later resize.
            let _ = SetWindowRgn(hwnd, HRGN::default(), true);
        }
        if self.vm.always_on_top {
            let _ = ramview_platform::win!(
                "SetWindowPos(topmost)",
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            );
        }

        Ok(hwnd)
    }

    pub(super) fn refresh_scale(&mut self) {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        self.set_scale(if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 });
    }

    pub(super) fn set_scale(&mut self, scale: f32) {
        if (self.scale - scale).abs() < 0.001 {
            return;
        }
        self.scale = scale;
        self.fonts.set_scale(scale);
        self.surface = None;
        self.settings_surface = None;
        self.recalc_layout();
    }

    pub(super) fn center_window(&mut self, width_dip: f32, height_dip: f32) {
        let width = (width_dip * self.scale).round() as i32;
        let height = (height_dip * self.scale).round() as i32;
        let screen_width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let screen_height = unsafe { GetSystemMetrics(SM_CYSCREEN) };

        unsafe {
            let _ = ramview_platform::win!(
                "SetWindowPos(center)",
                SetWindowPos(
                    self.hwnd,
                    None,
                    (screen_width - width) / 2,
                    (screen_height - height) / 2,
                    width,
                    height,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            );
        }
    }

    /// Restores the persisted overlay rectangle (stored in DIPs) when it still
    /// intersects a monitor; otherwise the caller falls back to centering.
    pub(super) fn restore_saved_geometry(&mut self) -> bool {
        if !self.had_settings_file {
            return false;
        }
        let settings = self.settings.current_settings();
        let scale = self.scale.max(0.1) as f64;
        let width = (settings.overlay_width * scale).round() as i32;
        let height = (settings.overlay_height * scale).round() as i32;
        if width < 200 || height < 60 {
            return false;
        }
        let left = (settings.overlay_left * scale).round() as i32;
        let top = (settings.overlay_top * scale).round() as i32;
        let rect = RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        };
        unsafe {
            if MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_invalid() {
                return false;
            }
            SetWindowPos(
                self.hwnd,
                None,
                rect.left,
                rect.top,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
            .is_ok()
        }
    }

    pub(super) fn current_window_rect(&self) -> Option<RECT> {
        if self.hwnd.is_invalid() {
            return None;
        }
        unsafe {
            if IsZoomed(self.hwnd).as_bool() {
                let mut placement = WINDOWPLACEMENT {
                    length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                if GetWindowPlacement(self.hwnd, &mut placement).is_ok() {
                    return Some(placement.rcNormalPosition);
                }
            }
            let mut rect = RECT::default();
            GetWindowRect(self.hwnd, &mut rect).ok().map(|_| rect)
        }
    }

    /// Captures window geometry (DIPs), app mode and live HUD toggles into `settings`.
    pub(super) fn sync_settings_from_window(
        &self,
        settings: &mut ramview_core::models::AppSettings,
    ) {
        if let Some(rect) = self.current_window_rect() {
            let scale = self.scale.max(0.1) as f64;
            settings.overlay_left = rect.left as f64 / scale;
            settings.overlay_top = rect.top as f64 / scale;
            settings.overlay_width = (rect.right - rect.left) as f64 / scale;
            settings.overlay_height = (rect.bottom - rect.top) as f64 / scale;
        }
        settings.app_mode = self.vm.app_mode.clone();
        settings.is_grouped = self.vm.is_grouped;
        settings.always_on_top = self.vm.always_on_top;
        settings.click_through = self.vm.click_through;
        settings.lock_position = self.vm.lock_position;
        settings.filter_preset = self.vm.filter_preset.clone();
        settings.language = self.vm.language;
    }

    pub(super) fn persist_window_state(&mut self) {
        if self.current_window_rect().is_none() {
            return;
        }
        let mut settings = self.settings.current_settings().clone();
        self.sync_settings_from_window(&mut settings);
        if !self.settings.save_settings(settings) {
            self.notify_save_failure();
        }
    }

    pub(super) fn notify_save_failure(&self) {
        if let Some(shell) = &self.shell {
            shell.show_balloon(
                tr(self.vm.language, "Settings not saved", "设置保存失败"),
                tr(
                    self.vm.language,
                    "Could not write settings.json. Check folder permissions.",
                    "无法写入 settings.json，请检查目录权限。",
                ),
            );
        }
    }

    pub(super) fn hide_window(&mut self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        self.window_hidden = true;
        self.hover = None;
        self.tooltip_visible = false;
        self.search.focused = false;
        self.close_settings();
        self.close_support();
    }

    pub(super) fn resize_for_mode(&mut self) {
        let compact = self.vm.app_mode == APP_MODE_COMPACT_STRIP;
        let height = ((if compact { 120.0 } else { 460.0 }) * self.scale).round() as i32;
        let (width, _) = self.client_size();
        if width <= 0 {
            return;
        }
        unsafe {
            if IsZoomed(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_RESTORE);
            }
            let _ = ramview_platform::win!(
                "SetWindowPos(resize_for_mode)",
                SetWindowPos(
                    self.hwnd,
                    None,
                    0,
                    0,
                    width,
                    height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                )
            );
        }
    }

    pub(super) fn update_layered_alpha(&self, hwnd: HWND) {
        let alpha = (self.vm.window_opacity.clamp(0.05, 1.0) * 255.0).round() as u8;
        unsafe {
            let _ = ramview_platform::win!(
                "SetLayeredWindowAttributes",
                SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA)
            );
        }
    }

    pub(super) fn apply_topmost(&self) {
        unsafe {
            let target = if self.vm.always_on_top {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let _ = ramview_platform::win!(
                "SetWindowPos(apply_topmost)",
                SetWindowPos(
                    self.hwnd,
                    target,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            );
        }
    }

    pub(super) fn apply_click_through(&self) {
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{
                GetWindowLongW, SetWindowLongW, GWL_EXSTYLE, WS_EX_TRANSPARENT,
            };
            let mut style = GetWindowLongW(self.hwnd, GWL_EXSTYLE);
            let flag = WS_EX_TRANSPARENT.0 as i32;
            if self.vm.click_through {
                style |= flag;
            } else {
                style &= !flag;
            }
            SetWindowLongW(self.hwnd, GWL_EXSTYLE, style);
        }
    }

    pub(super) unsafe fn create_support_window(
        &self,
        instance: windows::Win32::Foundation::HINSTANCE,
    ) -> Option<HWND> {
        let class = native_wide(SUPPORT_CLASS);
        let class_name = PCWSTR::from_raw(class.as_ptr());

        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(support_wndproc),
            hInstance: instance,
            hIcon: app_icon(instance),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&window_class);

        let width = (380.0 * self.scale).round() as i32;
        let height = (392.0 * self.scale).round() as i32;
        let screen_width = GetSystemMetrics(SM_CXSCREEN);
        let screen_height = GetSystemMetrics(SM_CYSCREEN);
        let mut owner = RECT::default();
        let _ = GetWindowRect(self.hwnd, &mut owner);
        let (mut x, mut y) = if owner.right > owner.left && owner.bottom > owner.top {
            (
                (owner.left + owner.right - width) / 2,
                (owner.top + owner.bottom - height) / 2,
            )
        } else {
            ((screen_width - width) / 2, (screen_height - height) / 2)
        };
        x = x.clamp(0, (screen_width - width).max(0));
        y = y.clamp(0, (screen_height - height).max(0));

        let title = native_wide(tr(self.vm.language, "Support Developer", "支持开发者"));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            PCWSTR::from_raw(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            width,
            height,
            self.hwnd,
            None,
            instance,
            None,
        )
        .ok()?;
        if !try_round_window(hwnd) {
            let _ = SetWindowRgn(
                hwnd,
                CreateRoundRectRgn(
                    0,
                    0,
                    width + 1,
                    height + 1,
                    (24.0 * self.scale) as i32,
                    (24.0 * self.scale) as i32,
                ),
                true,
            );
        }
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );

        Some(hwnd)
    }

    pub(super) unsafe fn create_settings_window(
        &self,
        instance: windows::Win32::Foundation::HINSTANCE,
    ) -> Option<HWND> {
        let class = native_wide(SETTINGS_CLASS);
        let class_name = PCWSTR::from_raw(class.as_ptr());

        let window_class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(settings_wndproc),
            hInstance: instance,
            hIcon: app_icon(instance),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassW(&window_class);

        let width = (440.0 * self.scale).round() as i32;
        let height = (520.0 * self.scale).round() as i32;
        let screen_width = GetSystemMetrics(SM_CXSCREEN);
        let screen_height = GetSystemMetrics(SM_CYSCREEN);

        let title = native_wide(&settings_window_title(self.vm.language));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            PCWSTR::from_raw(title.as_ptr()),
            WS_POPUP,
            (screen_width - width) / 2,
            (screen_height - height) / 2,
            width,
            height,
            self.hwnd,
            None,
            instance,
            None,
        )
        .ok()?;
        if !try_round_window(hwnd) {
            let _ = SetWindowRgn(
                hwnd,
                CreateRoundRectRgn(
                    0,
                    0,
                    width + 1,
                    height + 1,
                    (24.0 * self.scale) as i32,
                    (24.0 * self.scale) as i32,
                ),
                true,
            );
        }
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        );

        Some(hwnd)
    }
}

/// Settings window caption with the version compiled into the binary.
pub(super) fn settings_window_title(language: Language) -> String {
    let version = env!("CARGO_PKG_VERSION");
    match language {
        Language::Chinese => format!("RAM View v{version} — 设置"),
        Language::English => format!("RAM View v{version} — Settings"),
    }
}

pub(super) fn app_icon(instance: windows::Win32::Foundation::HINSTANCE) -> HICON {
    // Icon resource id 1 is emitted by ramview.rc.
    unsafe { LoadIconW(instance, PCWSTR::from_raw(1 as *const u16)).unwrap_or_default() }
}

/// Windows 11 lets DWM round the window with anti-aliased corners. Falls back to
/// a window region on older builds.
pub(super) fn try_round_window(hwnd: HWND) -> bool {
    unsafe {
        let preference = DWMWCP_ROUND;
        let rounded = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &preference as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok();

        if rounded {
            let border = crate::render::Rgb::new(0x2E, 0x36, 0x42).colorref();
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border as *const _ as *const core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }

        rounded
    }
}

/// Acquires the per-session single-instance mutex; None when another instance owns it.
pub(super) fn acquire_single_instance() -> Option<HANDLE> {
    let name = native_wide(SINGLE_INSTANCE_MUTEX);
    unsafe {
        SetLastError(ERROR_SUCCESS);
        match CreateMutexW(None, false, PCWSTR::from_raw(name.as_ptr())) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(handle);
                    None
                } else {
                    Some(handle)
                }
            }
            // If the mutex cannot be created at all, do not block startup.
            Err(_) => Some(HANDLE::default()),
        }
    }
}

pub(super) fn show_window_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe {
        let name = native_wide(SHOW_MESSAGE_NAME);
        RegisterWindowMessageW(PCWSTR::from_raw(name.as_ptr()))
    })
}

/// Asks the already running instance to show its HUD window.
pub(super) fn notify_existing_instance() {
    let class = native_wide(MAIN_CLASS);
    unsafe {
        if let Ok(hwnd) = FindWindowW(PCWSTR::from_raw(class.as_ptr()), PCWSTR::null()) {
            if !hwnd.is_invalid() {
                let _ = PostMessageW(hwnd, show_window_message(), WPARAM(0), LPARAM(0));
                let _ = SetForegroundWindow(hwnd);
            }
        }
    }
}
