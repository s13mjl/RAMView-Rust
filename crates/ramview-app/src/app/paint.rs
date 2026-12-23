use super::*;

impl RamViewApp {
    pub(super) fn invalidate(&self) {
        if !self.hwnd.is_invalid() {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }

    pub(super) fn paint_main(&mut self, hwnd: HWND) {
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

    pub(super) fn paint_settings(&mut self, hwnd: HWND) {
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

    pub(super) fn paint_support(&mut self, hwnd: HWND) {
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
}
