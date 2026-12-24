use super::window_host::show_window_message;
use super::*;

impl RamViewApp {
    pub(super) fn update_hover(&mut self, x: i32, y: i32) {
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

    pub(super) unsafe fn handle_main(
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
                    let _ = SendMessageW(
                        hwnd,
                        WM_NCLBUTTONDOWN,
                        WPARAM(HTCAPTION as usize),
                        LPARAM(0),
                    );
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
                    // Use the live pointer position: WM_SETCURSOR precedes WM_MOUSEMOVE,
                    // so the cached hover hit can still describe the previous widget.
                    let point = cursor_client_point(hwnd);
                    let over_search = point
                        .zip(self.search.box_rect)
                        .is_some_and(|(point, rect)| contains(&rect, point.x, point.y));
                    let over_clickable = point
                        .and_then(|point| hit_test(&self.hits, point.x, point.y))
                        .as_ref()
                        .is_some_and(is_clickable);
                    let cursor = if over_search {
                        text_field_cursor()
                    } else if over_clickable {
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
                                if has_tooltip(hit) && self.hover_since.elapsed().as_millis() >= 400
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
                            if let Some(text) = ramview_platform::clipboard::get_text(self.hwnd) {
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
                        // Tab leaves the search box and focuses the first treemap tile.
                        VK_TAB => {
                            self.search.focused = false;
                            self.move_keyboard_box(1);
                        }
                        _ => {}
                    }

                    if changed {
                        self.apply_search();
                    }
                    self.invalidate();
                    return Some(LRESULT(0));
                }

                let key = wparam.0 as u32;
                if self.keyboard_box.is_some() {
                    match key {
                        VK_ESCAPE => {
                            self.keyboard_box = None;
                            self.invalidate();
                            return Some(LRESULT(0));
                        }
                        VK_RETURN => {
                            self.open_keyboard_selection();
                            return Some(LRESULT(0));
                        }
                        VK_TAB | VK_RIGHT | VK_DOWN => {
                            self.move_keyboard_box(1);
                            return Some(LRESULT(0));
                        }
                        VK_LEFT | VK_UP => {
                            self.move_keyboard_box(-1);
                            return Some(LRESULT(0));
                        }
                        _ => {}
                    }
                } else if self.vm.selected_process.is_some() && key == VK_ESCAPE {
                    self.vm.selected_process = None;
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
                info.ptMinTrackSize.y = ((if compact { 60.0 } else { 180.0 }) * self.scale) as i32;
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

    pub(super) unsafe fn handle_settings(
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
                let numeric_hit = match hit.as_ref() {
                    Some(HitId::SettingsInterval) => Some(0u8),
                    Some(HitId::SettingsHighThreshold) => Some(1),
                    Some(HitId::SettingsCriticalThreshold) => Some(2),
                    _ => None,
                };
                if let Some(index) = numeric_hit {
                    self.focus_numeric_field(index);
                    let _ = SetFocus(hwnd);
                } else {
                    if let Some(active) = self.active_numeric_field() {
                        self.commit_numeric_field(active);
                        self.clear_numeric_focus();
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
                if let Some(active) = self.active_numeric_field() {
                    let mut inserted = false;
                    if let Some(character) = char::from_u32(wparam.0 as u32) {
                        let field = match active {
                            0 => &mut self.settings_interval,
                            1 => &mut self.settings_high,
                            _ => &mut self.settings_critical,
                        };
                        let acceptable = if active == 0 {
                            character.is_ascii_digit()
                                || (character == '.' && !field.text.contains('.'))
                        } else {
                            character.is_ascii_digit()
                        };
                        let max_len = if active == 0 { 6 } else { 3 };
                        if acceptable && (field.selection().is_some() || field.text.len() < max_len)
                        {
                            field.insert(&character.to_string());
                            inserted = true;
                        }
                    }
                    if inserted {
                        self.numeric_field_changed(active);
                    }
                    let _ = InvalidateRect(hwnd, None, false);
                    return Some(LRESULT(0));
                }
                None
            }
            WM_KEYDOWN => {
                if let Some(active) = self.active_numeric_field() {
                    let key = wparam.0 as u32;
                    let shift = (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0;
                    let control = (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0;
                    let mut changed = false;
                    let mut finish: Option<bool> = None;
                    {
                        let field = match active {
                            0 => &mut self.settings_interval,
                            1 => &mut self.settings_high,
                            _ => &mut self.settings_critical,
                        };
                        match key {
                            VK_BACK => changed = field.backspace(),
                            VK_DELETE => changed = field.delete_forward(),
                            VK_LEFT => field.move_caret(false, shift),
                            VK_RIGHT => field.move_caret(true, shift),
                            VK_HOME => field.home(shift),
                            VK_END => field.end(shift),
                            KEY_A if control => field.select_all(),
                            KEY_C if control => {
                                let text = field
                                    .selected_text()
                                    .map(str::to_string)
                                    .unwrap_or_else(|| field.text.clone());
                                if !text.is_empty() {
                                    ramview_platform::clipboard::set_text(hwnd, &text);
                                }
                            }
                            KEY_V if control => {
                                if let Some(text) = ramview_platform::clipboard::get_text(hwnd) {
                                    let max_len = if active == 0 { 6 } else { 3 };
                                    let filtered: String = text
                                        .chars()
                                        .filter(|character| {
                                            character.is_ascii_digit()
                                                || (active == 0 && *character == '.')
                                        })
                                        .take(max_len)
                                        .collect();
                                    if !filtered.is_empty() {
                                        field.insert(&filtered);
                                        changed = true;
                                    }
                                }
                            }
                            VK_ESCAPE => {
                                if active == 0 {
                                    field.text = settings_window::format_seconds(
                                        self.settings_form.refresh_seconds,
                                    );
                                } else {
                                    let value = if active == 1 {
                                        self.settings_form.high_threshold
                                    } else {
                                        self.settings_form.critical_threshold
                                    };
                                    field.text = format!("{value:.0}");
                                }
                                field.caret = field.text.len();
                                field.anchor = None;
                                finish = Some(false);
                            }
                            VK_RETURN => finish = Some(true),
                            _ => {}
                        }
                    }

                    if let Some(commit) = finish {
                        if commit {
                            self.commit_numeric_field(active);
                        }
                        match active {
                            0 => self.settings_interval.focused = false,
                            1 => self.settings_high.focused = false,
                            _ => self.settings_critical.focused = false,
                        }
                    } else if changed {
                        self.numeric_field_changed(active);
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
                    let live_hit = cursor_client_point(hwnd)
                        .and_then(|point| hit_test(&self.settings_hits, point.x, point.y));
                    let over_field = matches!(
                        live_hit,
                        Some(HitId::SettingsInterval)
                            | Some(HitId::SettingsHighThreshold)
                            | Some(HitId::SettingsCriticalThreshold)
                    );
                    let cursor = if over_field {
                        text_field_cursor()
                    } else if live_hit.as_ref().is_some_and(is_clickable) {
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

    pub(super) unsafe fn handle_support(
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
                    let over_clickable = cursor_client_point(hwnd)
                        .and_then(|point| hit_test(&self.support_hits, point.x, point.y))
                        .as_ref()
                        .is_some_and(is_clickable);
                    let cursor = if over_clickable {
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
}

pub(super) fn has_tooltip(id: &HitId) -> bool {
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

pub(super) fn loword(value: isize) -> u16 {
    (value as u32 & 0xFFFF) as u16
}

pub(super) fn hiword(value: isize) -> u16 {
    ((value as u32 >> 16) & 0xFFFF) as u16
}

/// Live pointer position in `hwnd`'s client coordinates. WM_SETCURSOR arrives
/// before WM_MOUSEMOVE, so the cached `self.cursor` can still point at the spot
/// the pointer just left.
pub(super) fn cursor_client_point(hwnd: HWND) -> Option<POINT> {
    unsafe {
        let mut point = POINT::default();
        GetCursorPos(&mut point).ok()?;
        let _ = ScreenToClient(hwnd, &mut point);
        Some(point)
    }
}

/// Text fields show an I-beam; buttons and links keep the hand.
pub(super) fn text_field_cursor() -> HCURSOR {
    unsafe { LoadCursorW(None, IDC_IBEAM).unwrap_or_default() }
}
