use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Instant;

use ramview_core::i18n::{tr, Language};
use ramview_core::models::{ProcessMemoryInfo, APP_MODE_COMPACT_STRIP};
use ramview_platform::api_server::{
    generate_api_token, new_snapshot_cache, ApiPolicy, LocalApiServer, SnapshotCache,
};
use ramview_platform::icon_extractor::IconExtractor;
use ramview_platform::process_monitor::ProcessMonitor;
use ramview_platform::ram_monitor::RAMMonitor;
use ramview_platform::settings_service::SettingsService;
use ramview_platform::shell::{ShellEvent, ShellService};
use ramview_platform::startup::StartupManager;
use ramview_platform::terminator::ProcessTerminator;
use ramview_platform::window;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, COLORREF, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE,
    HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateRoundRectRgn, EndPaint, InvalidateRect, MonitorFromRect,
    ScreenToClient, SetWindowRgn, UpdateWindow, HRGN, MONITOR_DEFAULTTONULL, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::Ime::{
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCompositionWindow,
    COMPOSITIONFORM, CFS_POINT, GCS_COMPSTR, GCS_RESULTSTR, IME_COMPOSITION_STRING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hit::{contains, hit_test, HitId, HitRegion};
use crate::layout;
use crate::native_wide;
use crate::render::{FontCache, IconCache, Surface};
use crate::search::SearchField;
use crate::treemap::{key_for, AnimatedTreemap};
use crate::ui::main_window;
use crate::ui::settings_window::{self, SettingsForm};
use crate::ui::support_window;
use crate::viewmodel::MainViewModel;
use crate::worker::{PollConfig, PollWorker, Polled};

static APP_PTR: AtomicPtr<RamViewApp> = AtomicPtr::new(std::ptr::null_mut());

const MSG_WAKE: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
const WM_NCUAHDRAWFRAME: u32 = 0x00AF;
const TIMER_TICK: usize = 1;
const MAIN_CLASS: &str = "RAMViewMainWindow";
const SETTINGS_CLASS: &str = "RAMViewSettingsWindow";
const SUPPORT_CLASS: &str = "RAMViewSupportWindow";
const SINGLE_INSTANCE_MUTEX: &str = "Local\\RAMView.Rust.SingleInstance";
const SHOW_MESSAGE_NAME: &str = "RAMView.Show";

const VK_BACK: u32 = 0x08;
const VK_RETURN: u32 = 0x0D;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_ESCAPE: u32 = 0x1B;
const VK_END: u32 = 0x23;
const VK_HOME: u32 = 0x24;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;
const VK_DELETE: u32 = 0x2E;
const KEY_A: u32 = 0x41;
const KEY_C: u32 = 0x43;
const KEY_V: u32 = 0x56;
const KEY_X: u32 = 0x58;

pub struct TerminateResult {
    pub process_name: String,
    pub success: bool,
}

pub struct RamViewApp {
    pub hwnd: HWND,
    pub settings: SettingsService,
    pub vm: MainViewModel,
    pub terminator: Arc<ProcessTerminator>,
    pub api_server: Option<LocalApiServer>,
    api_policy: Arc<Mutex<ApiPolicy>>,
    snapshot_cache: SnapshotCache,
    pub shell: Option<ShellService>,
    pub worker: Option<PollWorker>,

    pub scale: f32,
    pub surface: Option<Surface>,
    pub fonts: FontCache,
    pub icons: IconCache,
    pub treemap: AnimatedTreemap,
    pub strip_scroll: i32,

    pub hits: Vec<HitRegion>,
    pub hover: Option<HitId>,
    pub tooltip_visible: bool,
    hover_since: Instant,
    pub pressed: Option<HitId>,
    pub cursor: POINT,
    pub search: SearchField,
    pub caret_phase: bool,

    pub settings_hwnd: HWND,
    pub settings_surface: Option<Surface>,
    pub settings_hits: Vec<HitRegion>,
    pub settings_hover: Option<HitId>,
    pub settings_pressed: Option<HitId>,
    pub settings_drag: Option<u8>,
    pub settings_scroll: i32,
    pub settings_max_scroll: i32,
    settings_scroll_accum: f64,
    pub settings_form: SettingsForm,
    pub settings_interval: SearchField,
    pub sponsor_popup: bool,
    settings_language_backup: Language,

    pub support_hwnd: HWND,
    pub support_surface: Option<Surface>,
    pub support_hits: Vec<HitRegion>,
    pub support_hover: Option<HitId>,
    pub support_pressed: Option<HitId>,
    pub support_show_qr: bool,

    terminate_tx: mpsc::Sender<TerminateResult>,
    terminate_rx: mpsc::Receiver<TerminateResult>,

    started: Instant,
    window_hidden: bool,
    exiting: bool,
    dwm_rounded: bool,
    had_settings_file: bool,
}

impl RamViewApp {
    fn new() -> Self {
        let mut settings = SettingsService::new(None);
        let had_settings_file = settings.settings_path().is_file();
        let mut loaded = settings.load_settings();
        if loaded.allow_remote_kill && loaded.api_token.trim().is_empty() {
            loaded.api_token = generate_api_token();
            let _ = settings.save_settings(loaded.clone());
        }
        let language = loaded.language;
        let mut vm = MainViewModel::new(&loaded);
        vm.language = language;
        vm.status_message = tr(language, "Ready", "就绪").to_string();
        let (terminate_tx, terminate_rx) = mpsc::channel();

        Self {
            hwnd: HWND::default(),
            settings_form: SettingsForm::from_settings(
                &loaded,
                StartupManager::is_startup_enabled(),
                language,
            ),
            settings,
            vm,
            terminator: Arc::new(ProcessTerminator::new()),
            api_server: None,
            api_policy: Arc::new(Mutex::new(ApiPolicy::from_settings(&loaded))),
            snapshot_cache: new_snapshot_cache(),
            shell: None,
            worker: None,
            scale: 1.0,
            surface: None,
            fonts: FontCache::new(1.0),
            icons: IconCache::default(),
            treemap: AnimatedTreemap::new(),
            strip_scroll: 0,
            hits: Vec::new(),
            hover: None,
            tooltip_visible: false,
            hover_since: Instant::now(),
            pressed: None,
            cursor: POINT::default(),
            search: SearchField::default(),
            caret_phase: true,
            settings_hwnd: HWND::default(),
            settings_surface: None,
            settings_hits: Vec::new(),
            settings_hover: None,
            settings_pressed: None,
            settings_drag: None,
            settings_scroll: 0,
            settings_max_scroll: 0,
            settings_scroll_accum: 0.0,
            settings_interval: SearchField::default(),
            sponsor_popup: false,
            settings_language_backup: language,
            support_hwnd: HWND::default(),
            support_surface: None,
            support_hits: Vec::new(),
            support_hover: None,
            support_pressed: None,
            support_show_qr: false,
            terminate_tx,
            terminate_rx,
            started: Instant::now(),
            window_hidden: false,
            exiting: false,
            dwm_rounded: false,
            had_settings_file,
        }
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    // ---------------------------------------------------------------- run loop

    pub fn run() -> windows::core::Result<()> {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }

        // One HUD instance per session; a second launch surfaces the running window.
        let _single_instance = match acquire_single_instance() {
            Some(handle) => handle,
            None => {
                notify_existing_instance();
                return Ok(());
            }
        };

        let instance = unsafe { GetModuleHandleW(None) }
            .map(|module| windows::Win32::Foundation::HINSTANCE(module.0))
            .unwrap_or_default();

        let mut app = RamViewApp::new();
        APP_PTR.store(&mut app as *mut RamViewApp, Ordering::Relaxed);

        // The "Run at Windows startup" entry launches us with --minimized.
        let start_minimized = std::env::args()
            .skip(1)
            .any(|argument| argument.eq_ignore_ascii_case("--minimized"));

        let hwnd = unsafe { app.create_main_window(instance) }?;
        app.hwnd = hwnd;

        app.refresh_scale();
        if !app.restore_saved_geometry() {
            app.center_window(720.0, 480.0);
        }
        app.apply_click_through();
        app.init_services();

        if start_minimized {
            app.window_hidden = true;
        } else {
            unsafe {
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = UpdateWindow(hwnd);
            }
        }

        unsafe {
            SetTimer(hwnd, TIMER_TICK, 33, None);
        }

        let mut message = MSG::default();
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }

        app.shutdown();
        APP_PTR.store(std::ptr::null_mut(), Ordering::Relaxed);
        Ok(())
    }

    unsafe fn create_main_window(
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
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }

        Ok(hwnd)
    }

    fn refresh_scale(&mut self) {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        self.set_scale(if dpi > 0 { dpi as f32 / 96.0 } else { 1.0 });
    }

    fn set_scale(&mut self, scale: f32) {
        if (self.scale - scale).abs() < 0.001 {
            return;
        }
        self.scale = scale;
        self.fonts.set_scale(scale);
        self.surface = None;
        self.settings_surface = None;
        self.recalc_layout();
    }

    fn center_window(&mut self, width_dip: f32, height_dip: f32) {
        let width = (width_dip * self.scale).round() as i32;
        let height = (height_dip * self.scale).round() as i32;
        let screen_width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
        let screen_height = unsafe { GetSystemMetrics(SM_CYSCREEN) };

        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                None,
                (screen_width - width) / 2,
                (screen_height - height) / 2,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    /// Restores the persisted overlay rectangle (stored in DIPs) when it still
    /// intersects a monitor; otherwise the caller falls back to centering.
    fn restore_saved_geometry(&mut self) -> bool {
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

    fn current_window_rect(&self) -> Option<RECT> {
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
    fn sync_settings_from_window(&self, settings: &mut ramview_core::models::AppSettings) {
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

    fn persist_window_state(&mut self) {
        if self.current_window_rect().is_none() {
            return;
        }
        let mut settings = self.settings.current_settings().clone();
        self.sync_settings_from_window(&mut settings);
        if !self.settings.save_settings(settings) {
            self.notify_save_failure();
        }
    }

    fn notify_save_failure(&self) {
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

    fn init_services(&mut self) {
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
    fn report_startup_warnings(&self) {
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

    pub fn poll_config(&self) -> PollConfig {
        PollConfig {
            is_grouped: self.vm.is_grouped,
            show_system_processes: self.settings.current_settings().show_system_processes,
            filter_preset: self.vm.filter_preset.clone(),
            settings: self.settings.current_settings().clone(),
        }
    }

    pub fn trigger_poll(&self) {
        if let Some(worker) = &self.worker {
            worker.trigger(self.poll_config());
        }
    }

    fn shutdown(&mut self) {
        self.persist_window_state();
        if let Some(mut shell) = self.shell.take() {
            shell.shutdown();
        }
        if let Some(mut worker) = self.worker.take() {
            worker.shutdown();
        }
        self.api_server.take();
    }

    // ---------------------------------------------------------------- search

    fn apply_search(&mut self) {
        let text = self.search.text.clone();
        if text == self.vm.search_text {
            return;
        }
        self.vm.search_text = text;
        self.vm.apply_search_filter_highlighting();
        self.treemap.sync(&self.vm.treemap_items, self.now());
        self.invalidate();
    }

    fn copy_search(&self) {
        let text = self
            .search
            .selected_text()
            .map(|value| value.to_string())
            .unwrap_or_else(|| self.search.text.clone());
        if !text.is_empty() {
            ramview_platform::clipboard::set_text(self.hwnd, &text);
        }
    }

    fn position_ime(&self) {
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

    fn ime_string(&self, index: IME_COMPOSITION_STRING) -> String {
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

    // ---------------------------------------------------------------- drawing

    pub fn invalidate(&self) {
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }

    fn paint_main(&mut self, hwnd: HWND) {
        unsafe {
            let mut paint_struct = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut paint_struct);

            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let width = client.right - client.left;
            let height = client.bottom - client.top;

            if width > 0 && height > 0 {
                let needs_surface = match &self.surface {
                    Some(surface) => surface.width != width || surface.height != height,
                    None => true,
                };
                if needs_surface {
                    self.surface = Surface::new(width, height);
                }

                if let Some(surface) = self.surface.take() {
                    main_window::paint(self, &surface);
                    surface.blit_to(hdc);
                    self.surface = Some(surface);
                }
            }

            let _ = EndPaint(hwnd, &paint_struct);
        }
    }

    fn paint_settings(&mut self, hwnd: HWND) {
        unsafe {
            let mut paint_struct = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut paint_struct);

            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let width = client.right - client.left;
            let height = client.bottom - client.top;

            if width > 0 && height > 0 {
                let needs_surface = match &self.settings_surface {
                    Some(surface) => surface.width != width || surface.height != height,
                    None => true,
                };
                if needs_surface {
                    self.settings_surface = Surface::new(width, height);
                }

                if let Some(surface) = self.settings_surface.take() {
                    settings_window::paint(self, &surface);
                    surface.blit_to(hdc);
                    self.settings_surface = Some(surface);
                }
            }

            let _ = EndPaint(hwnd, &paint_struct);
        }
    }

    fn paint_support(&mut self, hwnd: HWND) {
        unsafe {
            let mut paint_struct = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut paint_struct);

            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let width = client.right - client.left;
            let height = client.bottom - client.top;

            if width > 0 && height > 0 {
                let needs_surface = match &self.support_surface {
                    Some(surface) => surface.width != width || surface.height != height,
                    None => true,
                };
                if needs_surface {
                    self.support_surface = Surface::new(width, height);
                }

                if let Some(surface) = self.support_surface.take() {
                    support_window::paint(self, &surface);
                    surface.blit_to(hdc);
                    self.support_surface = Some(surface);
                }
            }

            let _ = EndPaint(hwnd, &paint_struct);
        }
    }

    // ---------------------------------------------------------------- layout / state

    fn client_size(&self) -> (i32, i32) {
        unsafe {
            let mut client = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut client);
            (client.right, client.bottom)
        }
    }

    fn recalc_layout(&mut self) {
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

    fn apply_polled(&mut self, polled: Polled) {
        let shared = polled.shared;
        self.vm.snapshot = Some(shared.snapshot.clone());
        self.vm.processes = shared.processes.clone();
        self.vm.visual_state = shared.visual_state;
        self.recalc_layout();
        self.update_tray_tooltip();
    }

    fn update_tray_tooltip(&self) {
        let Some(snapshot) = &self.vm.snapshot else {
            return;
        };
        let tooltip = format!(
            "RAM View: {} / {} ({:.0}%)",
            snapshot.formatted_used(),
            snapshot.formatted_total(),
            snapshot.system_memory_usage_percentage()
        );
        if let Some(shell) = &self.shell {
            shell.update_tooltip(&tooltip);
        }
    }

    fn drain_events(&mut self) {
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

    fn handle_shell_event(&mut self, event: ShellEvent) {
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
            ShellEvent::Exit => {
                self.exiting = true;
                self.shutdown();
                unsafe {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
        }
        self.invalidate();
    }

    fn hide_window(&mut self) {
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

    fn resize_for_mode(&mut self) {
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
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                width,
                height,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }

    fn update_layered_alpha(&self, hwnd: HWND) {
        let alpha = (self.vm.window_opacity.clamp(0.05, 1.0) * 255.0).round() as u8;
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
        }
    }

    fn apply_topmost(&self) {
        unsafe {
            let target = if self.vm.always_on_top {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let _ = SetWindowPos(
                self.hwnd,
                target,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    fn apply_click_through(&self) {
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

    // ---------------------------------------------------------------- settings window

    fn open_support(&mut self) {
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

    unsafe fn create_support_window(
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

        let title = native_wide(tr(
            self.vm.language,
            "Support Developer",
            "支持开发者",
        ));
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

    fn close_support(&mut self) {
        if !self.support_hwnd.is_invalid() {
            unsafe {
                let _ = ShowWindow(self.support_hwnd, SW_HIDE);
            }
        }
        self.support_hover = None;
        self.support_pressed = None;
        self.support_show_qr = false;
    }

    fn open_settings(&mut self) {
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

    unsafe fn create_settings_window(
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
        let height = (460.0 * self.scale).round() as i32;
        let screen_width = GetSystemMetrics(SM_CXSCREEN);
        let screen_height = GetSystemMetrics(SM_CYSCREEN);

        let title = native_wide(tr(
            self.vm.language,
            "RAM View — Settings",
            "RAM View — 设置",
        ));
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

    fn close_settings(&mut self) {
        if !self.settings_hwnd.is_invalid() {
            unsafe {
                let _ = ShowWindow(self.settings_hwnd, SW_HIDE);
            }
        }
        self.settings_drag = None;
        self.settings_pressed = None;
        self.settings_interval.focused = false;
        self.sponsor_popup = false;
    }

    /// Clamps the typed poll interval to 0.1-600 seconds and normalizes the text.
    fn commit_interval(&mut self) {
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
    fn interval_changed(&mut self) {
        if let Ok(value) = self.settings_interval.text.parse::<f64>() {
            if value > 600.0 {
                self.settings_interval.text = "600".to_string();
                self.settings_interval.caret = 3;
                self.settings_interval.anchor = None;
            }
            self.settings_form.refresh_seconds = value.clamp(0.1, 600.0);
        }
    }

    /// Applies a UI language immediately: status text, tray menu, and a repaint.
    fn set_language(&mut self, language: Language) {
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
                let title = native_wide(tr(
                    language,
                    "RAM View — Settings",
                    "RAM View — 设置",
                ));
                let _ = SetWindowTextW(
                    self.settings_hwnd,
                    PCWSTR::from_raw(title.as_ptr()),
                );
                let _ = InvalidateRect(self.settings_hwnd, None, false);
            }
        }
    }

    /// Drops the language previewed in the settings window and closes it.
    fn cancel_settings(&mut self) {
        let backup = self.settings_language_backup;
        self.set_language(backup);
        self.close_settings();
    }

    fn save_settings(&mut self) {
        self.commit_interval();
        let form = self.settings_form.clone();
        let mut settings = self.settings.current_settings().clone();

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

    // ---------------------------------------------------------------- interaction

    fn update_hover(&mut self, x: i32, y: i32) {
        let hit = hit_test(&self.hits, x, y);
        if hit != self.hover {
            self.hover = hit;
            self.hover_since = Instant::now();
            self.tooltip_visible = false;
            unsafe {
                if !self.hwnd.is_invalid() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut track);
                }
            }
            self.invalidate();
        }
    }

    fn activate(&mut self, id: HitId) {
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
            HitId::ModalClose => {
                self.vm.selected_process = None;
            }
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

    fn request_terminate(&mut self, process: ProcessMemoryInfo) {
        let language = self.vm.language;
        if let Err(reason) =
            self.terminator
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
        let title = native_wide(tr(
            language,
            "End Process Confirmation",
            "结束进程确认",
        ));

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

    fn alert(&self, title: &str, message: &str) {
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

    // ---------------------------------------------------------------- message pump

    unsafe fn handle_main(
        &mut self,
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        match message {
            WM_PAINT => {
                self.paint_main(hwnd);
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            // WS_THICKFRAME gives native resize borders; drop the non-client frame
            // so the HUD still paints edge to edge.
            WM_NCCALCSIZE => Some(LRESULT(0)),
            WM_NCPAINT => Some(LRESULT(0)),
            WM_NCACTIVATE => Some(LRESULT(1)),
            WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => Some(LRESULT(0)),
            WM_NCHITTEST => {
                // A maximized window has no resize borders.
                if IsZoomed(hwnd).as_bool() {
                    return Some(LRESULT(HTCLIENT as isize));
                }
                let x = (lparam.0 as u32 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 as u32 >> 16) & 0xFFFF) as i16 as i32;
                let mut window = RECT::default();
                let _ = GetWindowRect(hwnd, &mut window);
                let edge = (8.0 * self.scale).round().max(6.0) as i32;

                let on_left = x - window.left < edge;
                let on_right = window.right - x < edge;
                let on_top = y - window.top < edge;
                let on_bottom = window.bottom - y < edge;

                let hit = match (on_left, on_right, on_top, on_bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCLIENT,
                };
                Some(LRESULT(hit as isize))
            }
            WM_SIZE => {
                let width = loword(lparam.0) as i32;
                let height = hiword(lparam.0) as i32;
                if !self.dwm_rounded {
                    let _ = SetWindowRgn(
                        hwnd,
                        CreateRoundRectRgn(
                            0,
                            0,
                            width + 1,
                            height + 1,
                            (28.0 * self.scale) as i32,
                            (28.0 * self.scale) as i32,
                        ),
                        true,
                    );
                }
                self.recalc_layout();
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                let dpi = (wparam.0 & 0xFFFF) as u32;
                self.set_scale(dpi as f32 / 96.0);
                let suggested = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                self.recalc_layout();
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                let x = loword(lparam.0) as i16 as i32;
                let y = hiword(lparam.0) as i16 as i32;
                self.cursor = POINT { x, y };
                self.update_hover(x, y);
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.hover = None;
                self.tooltip_visible = false;
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let x = loword(lparam.0) as i16 as i32;
                let y = hiword(lparam.0) as i16 as i32;

                if let Some(box_rect) = self.search.box_rect {
                    if contains(&box_rect, x, y) {
                        self.search.focused = true;
                        self.search.pending_caret_x = Some(x);
                        self.search.anchor = None;
                        self.invalidate();
                        unsafe {
                            let _ = SetFocus(hwnd);
                        }
                        return Some(LRESULT(0));
                    }
                }

                if self.search.focused {
                    self.search.focused = false;
                    self.search.pending_caret_x = None;
                    self.invalidate();
                }

                self.pressed = hit_test(&self.hits, x, y);
                if self.pressed.is_some() {
                    let _ = SetCapture(hwnd);
                } else if !self.vm.lock_position {
                    let _ = ReleaseCapture();
                    let _ = SendMessageW(hwnd, WM_NCLBUTTONDOWN, WPARAM(HTCAPTION as usize), LPARAM(0));
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                let x = loword(lparam.0) as i16 as i32;
                let y = hiword(lparam.0) as i16 as i32;
                let released = hit_test(&self.hits, x, y);
                let pressed = self.pressed.take();
                if let (Some(pressed), Some(released)) = (pressed, released) {
                    if pressed == released {
                        self.activate(pressed);
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL => {
                let delta = (wparam.0 >> 16) as i16 as i32;
                if self.vm.app_mode == APP_MODE_COMPACT_STRIP {
                    self.strip_scroll = (self.strip_scroll - delta / 120 * 48).max(0);
                    self.invalidate();
                }
                Some(LRESULT(0))
            }
            WM_SETCURSOR => {
                let hit_code = loword(lparam.0);
                if hit_code == HTCLIENT as u16 {
                    let over_search = cursor_client_point(hwnd)
                        .zip(self.search.box_rect)
                        .map_or(false, |(point, rect)| contains(&rect, point.x, point.y));
                    let cursor = if over_search {
                        text_field_cursor()
                    } else if self.hover.is_some() {
                        LoadCursorW(None, IDC_HAND).unwrap_or_default()
                    } else {
                        LoadCursorW(None, IDC_ARROW).unwrap_or_default()
                    };
                    unsafe {
                        SetCursor(cursor);
                    }
                    return Some(LRESULT(1));
                }
                None
            }
            WM_TIMER => {
                if wparam.0 == TIMER_TICK {
                    if IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool() {
                        let mut repaint = self.treemap.update(self.now());
                        if !self.tooltip_visible {
                            if let Some(hit) = &self.hover {
                                if has_tooltip(hit)
                                    && self.hover_since.elapsed().as_millis() >= 400
                                {
                                    self.tooltip_visible = true;
                                    repaint = true;
                                }
                            }
                        }
                        if self.search.focused || self.settings_interval.focused {
                            let phase = ((self.now() / 0.53) as i64) & 1 == 0;
                            if phase != self.caret_phase {
                                self.caret_phase = phase;
                                repaint = true;
                                if self.settings_interval.focused
                                    && !self.settings_hwnd.is_invalid()
                                {
                                    let _ = InvalidateRect(self.settings_hwnd, None, false);
                                }
                            }
                        }
                        if repaint {
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                    return Some(LRESULT(0));
                }
                None
            }
            MSG_WAKE => {
                self.drain_events();
                let _ = InvalidateRect(hwnd, None, false);
                Some(LRESULT(0))
            }
            WM_CHAR => {
                if self.search.focused {
                    if let Some(character) = char::from_u32(wparam.0 as u32) {
                        if !character.is_control() {
                            self.search.insert(&character.to_string());
                            self.apply_search();
                            self.invalidate();
                        }
                    }
                    return Some(LRESULT(0));
                }
                None
            }
            WM_KEYDOWN => {
                if self.search.focused {
                    let key = wparam.0 as u32;
                    let shift = (unsafe { GetKeyState(VK_SHIFT) } as u16 & 0x8000) != 0;
                    let control = (unsafe { GetKeyState(VK_CONTROL) } as u16 & 0x8000) != 0;
                    let mut changed = false;

                    match key {
                        VK_BACK => changed = self.search.backspace(),
                        VK_DELETE => changed = self.search.delete_forward(),
                        VK_LEFT => self.search.move_caret(false, shift),
                        VK_RIGHT => self.search.move_caret(true, shift),
                        VK_HOME => self.search.home(shift),
                        VK_END => self.search.end(shift),
                        KEY_A if control => self.search.select_all(),
                        KEY_C if control => self.copy_search(),
                        KEY_X if control => {
                            self.copy_search();
                            changed = self.search.delete_selection();
                        }
                        KEY_V if control => {
                            if let Some(text) =
                                ramview_platform::clipboard::get_text(self.hwnd)
                            {
                                self.search.insert(&text);
                                changed = true;
                            }
                        }
                        VK_ESCAPE => {
                            self.search.focused = false;
                            self.search.text.clear();
                            self.search.caret = 0;
                            self.search.anchor = None;
                            self.search.composition.clear();
                            self.search.composing = false;
                            changed = true;
                        }
                        VK_RETURN => {
                            self.search.focused = false;
                        }
                        _ => {}
                    }

                    if changed {
                        self.apply_search();
                    }
                    self.invalidate();
                    return Some(LRESULT(0));
                }
                None
            }
            WM_IME_STARTCOMPOSITION => {
                if self.search.focused {
                    self.search.composing = true;
                    self.position_ime();
                    self.invalidate();
                    return Some(LRESULT(0));
                }
                None
            }
            WM_IME_COMPOSITION => {
                if self.search.focused {
                    let flags = lparam.0 as u32;
                    if flags & GCS_RESULTSTR.0 != 0 {
                        let result = self.ime_string(GCS_RESULTSTR);
                        if !result.is_empty() {
                            self.search.insert(&result);
                        }
                        self.search.composition.clear();
                        self.search.composing = false;
                        self.apply_search();
                    } else if flags & GCS_COMPSTR.0 != 0 {
                        self.search.composition = self.ime_string(GCS_COMPSTR);
                        self.search.composing = true;
                        self.position_ime();
                    }
                    self.invalidate();
                    return Some(LRESULT(0));
                }
                None
            }
            WM_IME_ENDCOMPOSITION => {
                self.search.composing = false;
                self.search.composition.clear();
                self.invalidate();
                Some(LRESULT(0))
            }
            WM_GETMINMAXINFO => {
                let info = &mut *(lparam.0 as *mut MINMAXINFO);
                let compact = self.vm.app_mode == APP_MODE_COMPACT_STRIP;
                info.ptMinTrackSize.x = (340.0 * self.scale) as i32;
                info.ptMinTrackSize.y =
                    ((if compact { 60.0 } else { 180.0 }) * self.scale) as i32;
                Some(LRESULT(0))
            }
            WM_CLOSE => {
                if !self.exiting {
                    self.hide_window();
                }
                Some(LRESULT(0))
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                Some(LRESULT(0))
            }
            WM_SHOWWINDOW => {
                if wparam.0 != 0 {
                    self.window_hidden = false;
                }
                let _ = SetTimer(hwnd, TIMER_TICK, 33, None);
                Some(LRESULT(0))
            }
            other if other == show_window_message() => {
                unsafe {
                    if IsIconic(hwnd).as_bool() {
                        let _ = ShowWindow(hwnd, SW_RESTORE);
                    } else {
                        let _ = ShowWindow(hwnd, SW_SHOW);
                    }
                    let _ = SetForegroundWindow(hwnd);
                }
                self.window_hidden = false;
                self.invalidate();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    unsafe fn handle_settings(
        &mut self,
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        match message {
            WM_PAINT => {
                self.paint_settings(hwnd);
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_MOUSEMOVE => {
                let x = loword(lparam.0) as i16 as i32;
                let y = hiword(lparam.0) as i16 as i32;
                if let Some(index) = self.settings_drag {
                    self.settings_set_slider(index, x);
                    let _ = InvalidateRect(hwnd, None, false);
                } else {
                    let hit = hit_test(&self.settings_hits, x, y);
                    if hit != self.settings_hover {
                        self.settings_hover = hit;
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let x = loword(lparam.0) as i16 as i32;
                let y = hiword(lparam.0) as i16 as i32;
                let hit = hit_test(&self.settings_hits, x, y);
                let over_interval = hit
                    .as_ref()
                    .map_or(false, |id| matches!(id, HitId::SettingsInterval));
                if over_interval {
                    self.settings_interval.focused = true;
                    self.settings_interval.anchor = None;
                    self.settings_interval.caret = self.settings_interval.text.len();
                    let _ = SetFocus(hwnd);
                } else {
                    if self.settings_interval.focused {
                        self.commit_interval();
                        self.settings_interval.focused = false;
                    }
                    if let Some(HitId::SettingsSlider(index)) = hit {
                        self.settings_drag = Some(index);
                        let _ = SetCapture(hwnd);
                        self.settings_set_slider(index, x);
                    }
                }
                self.settings_pressed = hit;
                let _ = InvalidateRect(hwnd, None, false);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let x = loword(lparam.0) as i16 as i32;
                let y = hiword(lparam.0) as i16 as i32;
                let _ = ReleaseCapture();
                self.settings_drag = None;
                let released = hit_test(&self.settings_hits, x, y);
                let pressed = self.settings_pressed.take();
                if let (Some(pressed), Some(released)) = (pressed, released) {
                    if pressed == released {
                        self.activate_settings(pressed);
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                Some(LRESULT(0))
            }
            WM_CHAR => {
                if self.settings_interval.focused {
                    if let Some(character) = char::from_u32(wparam.0 as u32) {
                        let acceptable = character.is_ascii_digit()
                            || (character == '.'
                                && !self.settings_interval.text.contains('.'));
                        if acceptable {
                            let replaces_selection =
                                self.settings_interval.selection().is_some();
                            if replaces_selection || self.settings_interval.text.len() < 6 {
                                self.settings_interval.insert(&character.to_string());
                                self.interval_changed();
                            }
                        }
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                    return Some(LRESULT(0));
                }
                None
            }
            WM_KEYDOWN => {
                if self.settings_interval.focused {
                    let key = wparam.0 as u32;
                    let shift = (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0;
                    let control = (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0;
                    let mut changed = false;
                    match key {
                        VK_BACK => changed = self.settings_interval.backspace(),
                        VK_DELETE => changed = self.settings_interval.delete_forward(),
                        VK_LEFT => self.settings_interval.move_caret(false, shift),
                        VK_RIGHT => self.settings_interval.move_caret(true, shift),
                        VK_HOME => self.settings_interval.home(shift),
                        VK_END => self.settings_interval.end(shift),
                        KEY_A if control => self.settings_interval.select_all(),
                        KEY_V if control => {
                            if let Some(text) = ramview_platform::clipboard::get_text(hwnd) {
                                let digits: String = text
                                    .chars()
                                    .filter(|character| character.is_ascii_digit())
                                    .take(3)
                                    .collect();
                                if !digits.is_empty() {
                                    self.settings_interval.insert(&digits);
                                    changed = true;
                                }
                            }
                        }
                        VK_ESCAPE => {
                            self.settings_interval.text = settings_window::format_seconds(
                                self.settings_form.refresh_seconds,
                            );
                            self.settings_interval.caret = self.settings_interval.text.len();
                            self.settings_interval.anchor = None;
                            self.settings_interval.focused = false;
                        }
                        VK_RETURN => {
                            self.commit_interval();
                            self.settings_interval.focused = false;
                        }
                        _ => {}
                    }

                    if changed {
                        self.interval_changed();
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                    return Some(LRESULT(0));
                }
                if self.sponsor_popup && wparam.0 as u32 == VK_ESCAPE {
                    self.sponsor_popup = false;
                    let _ = InvalidateRect(hwnd, None, false);
                    return Some(LRESULT(0));
                }
                None
            }
            WM_MOUSEWHEEL => {
                if self.sponsor_popup {
                    return Some(LRESULT(0));
                }
                let delta = (wparam.0 >> 16) as i16 as i32;
                // Precision touchpads report small deltas (1-30) instead of whole
                // 120-unit notches, so accumulate fractional pixels across events.
                self.settings_scroll_accum += delta as f64 * (40.0 / 120.0);
                let pixels = self.settings_scroll_accum.trunc() as i32;
                if pixels != 0 {
                    self.settings_scroll_accum -= pixels as f64;
                    let before = self.settings_scroll;
                    self.settings_scroll =
                        (self.settings_scroll - pixels).clamp(0, self.settings_max_scroll);
                    if self.settings_scroll != before {
                        let _ = InvalidateRect(hwnd, None, false);
                    } else {
                        self.settings_scroll_accum = 0.0;
                    }
                }
                Some(LRESULT(0))
            }
            WM_SETCURSOR => {
                let hit_code = loword(lparam.0);
                if hit_code == HTCLIENT as u16 {
                    let over_field = cursor_client_point(hwnd)
                        .map(|point| {
                            matches!(
                                hit_test(&self.settings_hits, point.x, point.y),
                                Some(HitId::SettingsInterval)
                            )
                        })
                        .unwrap_or(false);
                    let passive = matches!(
                        self.settings_hover.as_ref(),
                        Some(HitId::SettingsSponsorBackdrop) | Some(HitId::SettingsSponsorCard)
                    );
                    let cursor = if over_field {
                        text_field_cursor()
                    } else if self.settings_hover.is_some() && !passive {
                        LoadCursorW(None, IDC_HAND).unwrap_or_default()
                    } else {
                        LoadCursorW(None, IDC_ARROW).unwrap_or_default()
                    };
                    SetCursor(cursor);
                    return Some(LRESULT(1));
                }
                None
            }
            WM_CLOSE => {
                self.close_settings();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn settings_set_slider(&mut self, index: u8, x: i32) {
        settings_window::set_slider_from_x(self, index, x);
    }

    unsafe fn handle_support(
        &mut self,
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        match message {
            WM_PAINT => {
                self.paint_support(hwnd);
                Some(LRESULT(0))
            }
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_MOUSEMOVE => {
                let x = loword(lparam.0) as i16 as i32;
                let y = hiword(lparam.0) as i16 as i32;
                let hit = hit_test(&self.support_hits, x, y);
                if hit != self.support_hover {
                    self.support_hover = hit;
                    let _ = InvalidateRect(hwnd, None, false);
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let x = loword(lparam.0) as i16 as i32;
                let y = hiword(lparam.0) as i16 as i32;
                self.support_pressed = hit_test(&self.support_hits, x, y);
                let _ = InvalidateRect(hwnd, None, false);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                let x = loword(lparam.0) as i16 as i32;
                let y = hiword(lparam.0) as i16 as i32;
                let released = hit_test(&self.support_hits, x, y);
                let pressed = self.support_pressed.take();
                if let (Some(pressed), Some(released)) = (pressed, released) {
                    if pressed == released {
                        self.activate_support(pressed);
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                Some(LRESULT(0))
            }
            WM_KEYDOWN => {
                if wparam.0 as u32 == VK_ESCAPE {
                    self.close_support();
                    return Some(LRESULT(0));
                }
                None
            }
            WM_SETCURSOR => {
                let hit_code = loword(lparam.0);
                if hit_code == HTCLIENT as u16 {
                    let cursor = if self.support_hover.is_some() {
                        LoadCursorW(None, IDC_HAND).unwrap_or_default()
                    } else {
                        LoadCursorW(None, IDC_ARROW).unwrap_or_default()
                    };
                    SetCursor(cursor);
                    return Some(LRESULT(1));
                }
                None
            }
            WM_CLOSE => {
                self.close_support();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn activate_support(&mut self, id: HitId) {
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

    fn activate_settings(&mut self, id: HitId) {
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

fn has_tooltip(id: &HitId) -> bool {
    matches!(
        id,
        HitId::Box(_)
            | HitId::StripItem(_)
            | HitId::ToggleMode
            | HitId::Settings
            | HitId::Coffee
            | HitId::Minimize
            | HitId::Maximize
            | HitId::CloseWindow
            | HitId::ToggleGroup
            | HitId::TogglePin
            | HitId::ToggleGhost
            | HitId::ToggleLock
    )
}

fn app_icon(instance: windows::Win32::Foundation::HINSTANCE) -> HICON {
    // Icon resource id 1 is emitted by ramview.rc.
    unsafe { LoadIconW(instance, PCWSTR::from_raw(1 as *const u16)).unwrap_or_default() }
}

/// Windows 11 lets DWM round the window with anti-aliased corners. Falls back to
/// a window region on older builds.
fn try_round_window(hwnd: HWND) -> bool {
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
fn acquire_single_instance() -> Option<HANDLE> {
    let name = native_wide(SINGLE_INSTANCE_MUTEX);
    unsafe {
        let _ = SetLastError(ERROR_SUCCESS);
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

fn show_window_message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    *MESSAGE.get_or_init(|| unsafe {
        let name = native_wide(SHOW_MESSAGE_NAME);
        RegisterWindowMessageW(PCWSTR::from_raw(name.as_ptr()))
    })
}

/// Asks the already running instance to show its HUD window.
fn notify_existing_instance() {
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

fn loword(value: isize) -> u16 {
    (value as u32 & 0xFFFF) as u16
}

fn hiword(value: isize) -> u16 {
    ((value as u32 >> 16) & 0xFFFF) as u16
}

/// Live pointer position in `hwnd`'s client coordinates. WM_SETCURSOR arrives
/// before WM_MOUSEMOVE, so the cached `self.cursor` can still point at the spot
/// the pointer just left.
fn cursor_client_point(hwnd: HWND) -> Option<POINT> {
    unsafe {
        let mut point = POINT::default();
        GetCursorPos(&mut point).ok()?;
        let _ = ScreenToClient(hwnd, &mut point);
        Some(point)
    }
}

/// Text fields show an I-beam; buttons and links keep the hand.
fn text_field_cursor() -> HCURSOR {
    unsafe { LoadCursorW(None, IDC_IBEAM).unwrap_or_default() }
}

unsafe extern "system" fn main_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let pointer = APP_PTR.load(Ordering::Relaxed);
    if pointer.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    let app = &mut *pointer;
    match app.handle_main(hwnd, message, wparam, lparam) {
        Some(result) => result,
        None => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe extern "system" fn settings_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let pointer = APP_PTR.load(Ordering::Relaxed);
    if pointer.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    let app = &mut *pointer;
    match app.handle_settings(hwnd, message, wparam, lparam) {
        Some(result) => result,
        None => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

unsafe extern "system" fn support_wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let pointer = APP_PTR.load(Ordering::Relaxed);
    if pointer.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    let app = &mut *pointer;
    match app.handle_support(hwnd, message, wparam, lparam) {
        Some(result) => result,
        None => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}
