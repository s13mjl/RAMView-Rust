use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Instant;

use ramview_core::i18n::{tr, Language};
use ramview_core::models::{ProcessMemoryInfo, SystemMemoryVisualState, APP_MODE_COMPACT_STRIP};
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
    ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCompositionWindow, CFS_POINT,
    COMPOSITIONFORM, GCS_COMPSTR, GCS_RESULTSTR, IME_COMPOSITION_STRING,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::alerts::{AlertEvent, AlertTracker};
use crate::hit::{contains, hit_test, is_clickable, HitId, HitRegion};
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
const VK_TAB: u32 = 0x09;
const VK_RETURN: u32 = 0x0D;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_ESCAPE: u32 = 0x1B;
const VK_END: u32 = 0x23;
const VK_HOME: u32 = 0x24;
const VK_LEFT: u32 = 0x25;
const VK_UP: u32 = 0x26;
const VK_RIGHT: u32 = 0x27;
const VK_DOWN: u32 = 0x28;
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
    /// Index into `vm.treemap_items` selected with the keyboard (Tab / arrows).
    pub keyboard_box: Option<usize>,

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
    pub settings_high: SearchField,
    pub settings_critical: SearchField,
    pub sponsor_popup: bool,
    settings_language_backup: Language,
    alerts: AlertTracker,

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
            keyboard_box: None,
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
            settings_high: SearchField::default(),
            settings_critical: SearchField::default(),
            sponsor_popup: false,
            settings_language_backup: language,
            alerts: AlertTracker::new(),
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
}

mod input;
mod paint;
mod services;
mod settings_ops;
mod window_host;

use self::window_host::{acquire_single_instance, notify_existing_instance};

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
