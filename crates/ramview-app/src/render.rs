use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::OnceLock;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{RECT, SIZE};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GetTextExtentPoint32W, IntersectClipRect, RestoreDC, SaveDC, SelectObject, SetBkMode,
    SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS,
    DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, FF_DONTCARE, HBITMAP,
    HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, SRCCOPY, TRANSPARENT,
};
use windows::Win32::Graphics::GdiPlus::{
    ColorAdjustType, ColorMatrix, ColorMatrixFlags, CombineMode, DashCap, FillMode, FlushIntention,
    GdipAddPathArc, GdipClosePathFigure, GdipCreateBitmapFromScan0, GdipCreateFromHDC,
    GdipCreateImageAttributes, GdipCreatePath, GdipCreatePen1, GdipCreateSolidFill,
    GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath, GdipDeletePen, GdipDisposeImage,
    GdipDisposeImageAttributes, GdipDrawEllipse, GdipDrawImageRectRectI, GdipDrawLine,
    GdipDrawPath, GdipFillEllipse, GdipFillPath, GdipFillRectangle, GdipFlush, GdipRestoreGraphics,
    GdipSaveGraphics, GdipSetClipRect, GdipSetImageAttributesColorMatrix, GdipSetInterpolationMode,
    GdipSetPenLineCap197819, GdipSetSmoothingMode, GdiplusStartup, GdiplusStartupInput, GpBitmap,
    GpBrush, GpGraphics, GpImage, GpImageAttributes, GpPath, GpPen, GpSolidFill, InterpolationMode,
    LineCap, SmoothingMode, Unit,
};

use crate::native_wide;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn argb(self) -> u32 {
        0xFF00_0000 | ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }

    pub fn colorref(self) -> windows::Win32::Foundation::COLORREF {
        windows::Win32::Foundation::COLORREF(
            self.r as u32 | ((self.g as u32) << 8) | ((self.b as u32) << 16),
        )
    }

    pub fn mix(self, fg: Rgb, alpha: f32) -> Rgb {
        let alpha = alpha.clamp(0.0, 1.0);
        Rgb {
            r: (self.r as f32 + (fg.r as f32 - self.r as f32) * alpha).round() as u8,
            g: (self.g as f32 + (fg.g as f32 - self.g as f32) * alpha).round() as u8,
            b: (self.b as f32 + (fg.b as f32 - self.b as f32) * alpha).round() as u8,
        }
    }
}

/// Alpha-composites `fg` (with `a` 0..255) over an opaque `bg`.
pub fn over(bg: Rgb, fg: Rgb, a: u8) -> Rgb {
    bg.mix(fg, a as f32 / 255.0)
}

pub const HUD: Rgb = Rgb::new(0x09, 0x0D, 0x14);
pub const WHITE: Rgb = Rgb::new(0xFF, 0xFF, 0xFF);
pub const TEXT_PRIMARY: Rgb = Rgb::new(0xF9, 0xFA, 0xFB);
pub const TEXT_SECONDARY: Rgb = Rgb::new(0xD1, 0xD5, 0xDB);
pub const TEXT_MUTED: Rgb = Rgb::new(0x94, 0xA3, 0xB8);
pub const TEXT_MUTED_2: Rgb = Rgb::new(0x9C, 0xA3, 0xAF);
pub const ACCENT: Rgb = Rgb::new(0x3B, 0x82, 0xF6);
pub const ACCENT_LIGHT: Rgb = Rgb::new(0x60, 0xA5, 0xFA);
pub const ACCENT_CYAN: Rgb = Rgb::new(0x93, 0xC5, 0xFD);
pub const SKY: Rgb = Rgb::new(0x38, 0xBD, 0xF8);
pub const CHIP_BLUE: Rgb = Rgb::new(0x25, 0x63, 0xEB);
pub const DANGER: Rgb = Rgb::new(0xEF, 0x44, 0x44);
pub const AMBER: Rgb = Rgb::new(0xD9, 0x77, 0x06);
pub const AMBER_BORDER: Rgb = Rgb::new(0xF5, 0x9E, 0x0B);
pub const GREEN: Rgb = Rgb::new(0x10, 0xB9, 0x81);

/// Characters that font linking renders with a CJK face (whose ideographic box
/// sits differently in the line cell than Latin ones).
pub fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x1100..=0x11FF     // Hangul Jamo
        | 0x2E80..=0x2EFF   // CJK radicals
        | 0x3000..=0x30FF   // CJK punctuation, Hiragana, Katakana
        | 0x3400..=0x4DBF   // unified ideographs extension A
        | 0x4E00..=0x9FFF   // unified ideographs
        | 0xF900..=0xFAFF   // compatibility ideographs
        | 0xFF00..=0xFFEF   // fullwidth forms
        | 0x20000..=0x3FFFF // extensions B and beyond
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy)]
pub struct TextOpts {
    pub halign: HAlign,
    pub vcenter: bool,
    pub ellipsis: bool,
    pub wrap: bool,
}

impl Default for TextOpts {
    fn default() -> Self {
        Self {
            halign: HAlign::Left,
            vcenter: true,
            ellipsis: false,
            wrap: false,
        }
    }
}

impl TextOpts {
    pub fn left(ellipsis: bool) -> Self {
        Self {
            ellipsis,
            ..Default::default()
        }
    }

    pub fn centered(ellipsis: bool) -> Self {
        Self {
            halign: HAlign::Center,
            ellipsis,
            ..Default::default()
        }
    }

    pub fn right(ellipsis: bool) -> Self {
        Self {
            halign: HAlign::Right,
            ellipsis,
            ..Default::default()
        }
    }
}

fn ensure_gdiplus() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| unsafe {
        let mut token = 0usize;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        let status = GdiplusStartup(&mut token, &input, std::ptr::null_mut());
        if status.0 != 0 {
            eprintln!("GDI+ startup failed: {}", status.0);
        }
    });
}

/// GDI font (ClearType text plus GDI+ shapes on the same DIB).
#[derive(Clone, Copy)]
pub struct Font {
    pub hfont: HFONT,
    /// Pixel em size the face was created with; also keys the ink cache.
    pub px: i32,
    pub bold: bool,
}

/// Saved GDI + GDI+ state for clipped painting.
#[derive(Clone, Copy)]
pub struct SurfaceState {
    gdip: u32,
    gdi: i32,
}

/// 32bpp top-down DIB with a memory DC, painted through GDI+ (anti-aliased).
type InkCacheMap = HashMap<(i32, bool, i32), HashMap<String, i32>>;

pub struct Surface {
    pub hdc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    pub width: i32,
    pub height: i32,
    graphics: *mut GpGraphics,
    /// DIB bits, kept for the off-screen render probe used in tests.
    #[allow(dead_code)]
    bits: *mut c_void,
    brushes: RefCell<HashMap<u32, *mut GpSolidFill>>,
    pens: RefCell<HashMap<(u32, u32, u8), *mut GpPen>>,
    /// (font px, bold, box height) -> text -> ink centre vs. line cell top.
    ink: RefCell<InkCacheMap>,
    /// (font px, bold) -> line cell height.
    cells: RefCell<HashMap<(i32, bool), i32>>,
}

impl Surface {
    pub fn new(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        ensure_gdiplus();

        unsafe {
            let hdc = CreateCompatibleDC(HDC(std::ptr::null_mut()));
            if hdc.is_invalid() {
                return None;
            }

            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB.0;

            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                HDC(std::ptr::null_mut()),
                &info,
                DIB_RGB_COLORS,
                &mut bits,
                None,
                0,
            )
            .ok()?;

            let old_bitmap = SelectObject(hdc, HGDIOBJ(bitmap.0));

            let mut graphics: *mut GpGraphics = std::ptr::null_mut();
            if GdipCreateFromHDC(hdc, &mut graphics).0 != 0 {
                SelectObject(hdc, old_bitmap);
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(hdc);
                return None;
            }

            let _ = GdipSetSmoothingMode(graphics, SmoothingMode(4)); // AntiAlias
            let _ = GdipSetInterpolationMode(graphics, InterpolationMode(6)); // HighQualityBicubic

            Some(Self {
                hdc,
                bitmap,
                old_bitmap,
                width,
                height,
                graphics,
                bits,
                brushes: RefCell::new(HashMap::new()),
                pens: RefCell::new(HashMap::new()),
                ink: RefCell::new(HashMap::new()),
                cells: RefCell::new(HashMap::new()),
            })
        }
    }

    pub fn graphics(&self) -> *mut GpGraphics {
        self.graphics
    }

    /// Drops per-frame cached brushes/pens; call once before painting a frame.
    pub fn begin_frame(&self) {
        unsafe {
            for (_, brush) in self.brushes.borrow_mut().drain() {
                let _ = GdipDeleteBrush(brush as *mut GpBrush);
            }
            for (_, pen) in self.pens.borrow_mut().drain() {
                let _ = GdipDeletePen(pen);
            }
        }
    }

    fn brush(&self, color: Rgb) -> *mut GpSolidFill {
        let argb = color.argb();
        if let Some(brush) = self.brushes.borrow().get(&argb) {
            return *brush;
        }
        let mut brush: *mut GpSolidFill = std::ptr::null_mut();
        unsafe {
            let _ = GdipCreateSolidFill(argb, &mut brush);
        }
        self.brushes.borrow_mut().insert(argb, brush);
        brush
    }

    fn pen(&self, color: Rgb, width: u32, round_caps: bool) -> *mut GpPen {
        let key = (color.argb(), width, round_caps as u8);
        if let Some(pen) = self.pens.borrow().get(&key) {
            return *pen;
        }
        let mut pen: *mut GpPen = std::ptr::null_mut();
        unsafe {
            let thickness = (width as f32 / 10.0).max(1.0);
            let _ = GdipCreatePen1(color.argb(), thickness, Unit(2), &mut pen);
            if round_caps {
                let _ = GdipSetPenLineCap197819(pen, LineCap(2), LineCap(2), DashCap(2));
            }
        }
        self.pens.borrow_mut().insert(key, pen);
        pen
    }

    pub fn fill(&self, rect: RECT, color: Rgb) {
        let brush = self.brush(color);
        unsafe {
            let _ = GdipFillRectangle(
                self.graphics,
                brush as *mut GpBrush,
                rect.left as f32,
                rect.top as f32,
                (rect.right - rect.left) as f32,
                (rect.bottom - rect.top) as f32,
            );
        }
    }

    /// Translucent fill composited over whatever was drawn underneath.
    pub fn fill_alpha(&self, rect: RECT, color: Rgb, alpha: u8) {
        let argb = ((alpha as u32) << 24) | (color.argb() & 0x00FF_FFFF);
        let mut brush: *mut GpSolidFill = std::ptr::null_mut();
        unsafe {
            if GdipCreateSolidFill(argb, &mut brush).0 != 0 {
                return;
            }
            let _ = GdipFillRectangle(
                self.graphics,
                brush as *mut GpBrush,
                rect.left as f32,
                rect.top as f32,
                (rect.right - rect.left) as f32,
                (rect.bottom - rect.top) as f32,
            );
            let _ = GdipDeleteBrush(brush as *mut GpBrush);
        }
    }

    pub fn clear(&self, color: Rgb) {
        self.fill(
            RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            },
            color,
        );
    }

    pub fn round_rect(&self, rect: RECT, radius: i32, fill: Option<Rgb>, border: Option<Rgb>) {
        let radius = radius.max(0) as f32;
        let mut path: *mut GpPath = std::ptr::null_mut();
        unsafe {
            if GdipCreatePath(FillMode(1), &mut path).0 != 0 {
                if let Some(color) = fill {
                    self.fill(rect, color);
                }
                return;
            }

            let x = rect.left as f32;
            let y = rect.top as f32;
            let w = (rect.right - rect.left) as f32;
            let h = (rect.bottom - rect.top) as f32;
            let d = (radius * 2.0).min(w).min(h);

            if d > 0.5 {
                let _ = GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
                let _ = GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
                let _ = GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
                let _ = GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
            } else {
                let _ = GdipAddPathArc(path, x, y, w, h, 0.0, 359.99);
            }
            let _ = GdipClosePathFigure(path);

            if let Some(color) = fill {
                let brush = self.brush(color);
                let _ = GdipFillPath(self.graphics, brush as *mut GpBrush, path);
            }
            if let Some(color) = border {
                let pen = self.pen(color, 10, false);
                let _ = GdipDrawPath(self.graphics, pen, path);
            }

            let _ = GdipDeletePath(path);
        }
    }

    pub fn round_rect_outline(&self, rect: RECT, radius: i32, color: Rgb, width: f32) {
        let radius = radius.max(0) as f32;
        let mut path: *mut GpPath = std::ptr::null_mut();
        unsafe {
            if GdipCreatePath(FillMode(1), &mut path).0 != 0 {
                return;
            }

            let x = rect.left as f32;
            let y = rect.top as f32;
            let w = (rect.right - rect.left) as f32;
            let h = (rect.bottom - rect.top) as f32;
            let d = (radius * 2.0).min(w).min(h);

            if d > 0.5 {
                let _ = GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
                let _ = GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
                let _ = GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
                let _ = GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
            }
            let _ = GdipClosePathFigure(path);

            let pen = self.pen(color, (width.max(0.1) * 10.0) as u32, false);
            let _ = GdipDrawPath(self.graphics, pen, path);
            let _ = GdipDeletePath(path);
        }
    }

    pub fn ellipse(&self, rect: RECT, color: Rgb) {
        let brush = self.brush(color);
        unsafe {
            let _ = GdipFillEllipse(
                self.graphics,
                brush as *mut GpBrush,
                rect.left as f32,
                rect.top as f32,
                (rect.right - rect.left) as f32,
                (rect.bottom - rect.top) as f32,
            );
        }
    }

    pub fn ellipse_outline(&self, rect: RECT, color: Rgb, width: i32) {
        let pen = self.pen(color, (width.max(1) * 10) as u32, true);
        unsafe {
            let _ = GdipDrawEllipse(
                self.graphics,
                pen,
                rect.left as f32,
                rect.top as f32,
                (rect.right - rect.left) as f32,
                (rect.bottom - rect.top) as f32,
            );
        }
    }

    pub fn line(&self, x1: i32, y1: i32, x2: i32, y2: i32, color: Rgb, width: i32) {
        let pen = self.pen(color, (width.max(1) * 10) as u32, true);
        unsafe {
            let _ = GdipDrawLine(
                self.graphics,
                pen,
                x1 as f32,
                y1 as f32,
                x2 as f32,
                y2 as f32,
            );
        }
    }

    pub fn line_f32(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: Rgb, width: f32) {
        let pen = self.pen(color, (width.max(0.1) * 10.0) as u32, true);
        unsafe {
            let _ = GdipDrawLine(self.graphics, pen, x1, y1, x2, y2);
        }
    }

    pub fn text(&self, text: &str, rect: RECT, font: Font, color: Rgb, opts: TextOpts) {
        if text.is_empty() {
            return;
        }
        let mut rect = rect;
        // Centre the glyphs, not the line cell: CJK labels otherwise ride high.
        if opts.vcenter && !opts.wrap {
            let nudge = self.ink_centre_nudge(text, font, rect);
            rect.top += nudge;
            rect.bottom += nudge;
        }
        self.text_raw(text, rect, font, color, opts);
    }

    /// Draws text exactly where GDI puts it, with no optical correction. Used by
    /// `text` after the nudge and by the ink measurement itself.
    fn text_raw(&self, text: &str, rect: RECT, font: Font, color: Rgb, opts: TextOpts) {
        if text.is_empty() {
            return;
        }

        let mut flags = DT_NOPREFIX.0;
        match opts.halign {
            HAlign::Left => flags |= DT_LEFT.0,
            HAlign::Center => flags |= DT_CENTER.0,
            HAlign::Right => flags |= DT_RIGHT.0,
        }
        if opts.wrap {
            flags |= DT_WORDBREAK.0;
        } else {
            flags |= DT_SINGLELINE.0;
            if opts.vcenter {
                flags |= DT_VCENTER.0;
            }
            if opts.ellipsis {
                flags |= DT_END_ELLIPSIS.0;
            }
        }

        let mut buffer: Vec<u16> = text.encode_utf16().collect();
        let mut rect = rect;
        unsafe {
            // Commit pending GDI+ shapes before switching to GDI ClearType text.
            let _ = GdipFlush(self.graphics, FlushIntention(1));
            SelectObject(self.hdc, HGDIOBJ(font.hfont.0));
            SetBkMode(self.hdc, TRANSPARENT);
            SetTextColor(self.hdc, color.colorref());
            DrawTextW(self.hdc, &mut buffer, &mut rect, DRAW_TEXT_FORMAT(flags));
        }
    }

    pub fn text_width(&self, text: &str, font: Font) -> i32 {
        if text.is_empty() {
            return 0;
        }
        let buffer: Vec<u16> = text.encode_utf16().collect();
        let mut size = SIZE::default();
        unsafe {
            SelectObject(self.hdc, HGDIOBJ(font.hfont.0));
            let _ = GetTextExtentPoint32W(self.hdc, &buffer, &mut size);
        }
        size.cx
    }

    pub fn text_height(&self, font: Font) -> i32 {
        let buffer: Vec<u16> = "Ag".encode_utf16().collect();
        let mut size = SIZE::default();
        unsafe {
            SelectObject(self.hdc, HGDIOBJ(font.hfont.0));
            let _ = GetTextExtentPoint32W(self.hdc, &buffer, &mut size);
        }
        size.cy
    }

    pub fn save(&self) -> SurfaceState {
        let mut gdip = 0u32;
        unsafe {
            let _ = GdipSaveGraphics(self.graphics, &mut gdip);
            SurfaceState {
                gdip,
                gdi: SaveDC(self.hdc),
            }
        }
    }

    pub fn restore(&self, state: SurfaceState) {
        unsafe {
            let _ = RestoreDC(self.hdc, state.gdi);
            let _ = GdipRestoreGraphics(self.graphics, state.gdip);
        }
    }

    pub fn clip(&self, rect: RECT) {
        unsafe {
            let _ = IntersectClipRect(self.hdc, rect.left, rect.top, rect.right, rect.bottom);
            let _ = GdipSetClipRect(
                self.graphics,
                rect.left as f32,
                rect.top as f32,
                (rect.right - rect.left) as f32,
                (rect.bottom - rect.top) as f32,
                CombineMode(1), // Intersect
            );
        }
    }

    pub fn blit_to(&self, destination: HDC) {
        unsafe {
            let _ = BitBlt(
                destination,
                0,
                0,
                self.width,
                self.height,
                self.hdc,
                0,
                0,
                SRCCOPY,
            );
        }
    }

    /// Writes the painted DIB to a PNG. Test-only: used by the render probe to
    /// inspect what the treemap actually draws.
    #[cfg(test)]
    pub fn save_png(&self, path: &std::path::Path) -> bool {
        unsafe {
            let _ = GdipFlush(self.graphics, FlushIntention(1));
            let _ = windows::Win32::Graphics::Gdi::GdiFlush();
        }
        let count = (self.width * self.height) as usize;
        let bgra = unsafe { std::slice::from_raw_parts(self.bits as *const u8, count * 4) };
        let mut rgba = vec![0u8; count * 4];
        for index in 0..count {
            rgba[index * 4] = bgra[index * 4 + 2];
            rgba[index * 4 + 1] = bgra[index * 4 + 1];
            rgba[index * 4 + 2] = bgra[index * 4];
            rgba[index * 4 + 3] = 255;
        }
        image::RgbaImage::from_raw(self.width as u32, self.height as u32, rgba)
            .map(|image| image.save(path).is_ok())
            .unwrap_or(false)
    }

    /// Vertical extremes of anything drawn over the cleared background.
    fn ink_rows(&self) -> Option<(i32, i32)> {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::GdiFlush();
        }
        let count = (self.width * self.height) as usize;
        let bgra = unsafe { std::slice::from_raw_parts(self.bits as *const u8, count * 4) };
        let mut top = i32::MAX;
        let mut bottom = i32::MIN;
        for y in 0..self.height {
            for x in 0..self.width {
                let base = ((y * self.width + x) * 4) as usize;
                let sum = bgra[base] as i32 + bgra[base + 1] as i32 + bgra[base + 2] as i32;
                if sum > 120 {
                    top = top.min(y);
                    bottom = bottom.max(y);
                }
            }
        }
        (top <= bottom).then_some((top, bottom))
    }

    /// Where `DT_VCENTER` puts the ink of `text` in a `height`-tall box, relative
    /// to the top of the line cell. Negative means the ink sits above the cell
    /// centre.
    ///
    /// GDI centres the font's line cell, not the glyphs, and the CJK face that
    /// font linking falls back to puts its ideographic box well above the Latin
    /// cap box. Measuring the real pixels keeps Chinese labels optically centred
    /// at every size instead of drifting high. The probe uses the caller's box
    /// height so the glyphs land on the same sub-pixel phase as the real draw.
    fn ink_centre_rel(&self, text: &str, font: Font, height: i32) -> Option<i32> {
        let key = (font.px, font.bold, height);
        if let Some(cached) = self
            .ink
            .borrow()
            .get(&key)
            .and_then(|per_font| per_font.get(text))
        {
            return Some(*cached);
        }

        if text.trim().is_empty() {
            return None;
        }

        let width = self.text_width(text, font) + 8;
        let cell = self.cell_height(font);
        let probe_height = height.max(cell);
        if width > 2048 || probe_height > 96 {
            return None;
        }
        // Scratch surface: one draw per (font, string, height), then cached.
        let top = 24;
        let scratch = Surface::new(width, top + probe_height + 8)?;
        scratch.clear(HUD);
        scratch.text_raw(
            text,
            RECT {
                left: 4,
                top,
                right: width,
                bottom: top + probe_height,
            },
            font,
            WHITE,
            TextOpts {
                halign: HAlign::Left,
                vcenter: true,
                ellipsis: false,
                wrap: false,
            },
        );
        let (ink_top, ink_bottom) = scratch.ink_rows()?;
        let cell_top = top as f32 + (probe_height - cell) as f32 / 2.0;
        let rel = ((ink_top + ink_bottom) as f32 / 2.0 - cell_top).round() as i32;
        self.ink
            .borrow_mut()
            .entry(key)
            .or_default()
            .insert(text.to_string(), rel);
        Some(rel)
    }

    /// Line cell height (GDI's `tmHeight`) for `font`, cached per face size.
    fn cell_height(&self, font: Font) -> i32 {
        let key = (font.px, font.bold);
        if let Some(cached) = self.cells.borrow().get(&key) {
            return *cached;
        }
        let height = self.text_height(font);
        self.cells.borrow_mut().insert(key, height);
        height
    }

    /// Pixel nudge that centres the rendered ink in `rect` instead of GDI's
    /// line cell.
    ///
    /// Only CJK strings are nudged: their glyphs come from a linked fallback
    /// face whose ideographic box rides above the Latin cap box, so they land
    /// ~1.5px high at UI sizes. Latin text is already placed correctly by
    /// `DT_VCENTER`, and "ink centring" would push its descenders back up.
    fn ink_centre_nudge(&self, text: &str, font: Font, rect: RECT) -> i32 {
        if !text.chars().any(is_cjk) {
            return 0;
        }
        let height = rect.bottom - rect.top;
        if height <= 0 {
            return 0;
        }
        let Some(rel) = self.ink_centre_rel(text, font, height) else {
            return 0;
        };
        let cell = self.cell_height(font);
        // What DT_VCENTER does: the cell is centred in the rect.
        let cell_top = (height - cell) as f32 / 2.0;
        let ink_center = cell_top + rel as f32;
        let target = height as f32 / 2.0;
        ((target - ink_center).round() as i32).clamp(-4, 4)
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            self.begin_frame();
            let _ = GdipDeleteGraphics(self.graphics);
            SelectObject(self.hdc, self.old_bitmap);
            let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            let _ = DeleteDC(self.hdc);
        }
    }
}

pub struct FontCache {
    scale: f32,
    fonts: HashMap<(i32, bool), Font>,
    icon_fonts: HashMap<i32, Font>,
}

impl FontCache {
    pub fn new(scale: f32) -> Self {
        ensure_gdiplus();
        Self {
            scale,
            fonts: HashMap::new(),
            icon_fonts: HashMap::new(),
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        if (self.scale - scale).abs() > f32::EPSILON {
            self.scale = scale;
            self.clear();
        }
    }

    fn clear(&mut self) {
        for (_, font) in self.fonts.drain() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(font.hfont.0));
            }
        }
        for (_, font) in self.icon_fonts.drain() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(font.hfont.0));
            }
        }
    }

    fn create(&mut self, face: &'static str, size: f32, bold: bool) -> Font {
        let px = ((size * self.scale).round() as i32).max(8);
        let gdi_face = native_wide(face);
        let hfont = unsafe {
            CreateFontW(
                -px,
                0,
                0,
                0,
                if bold { 700 } else { 400 },
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                CLEARTYPE_QUALITY.0 as u32,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                PCWSTR::from_raw(gdi_face.as_ptr()),
            )
        };

        Font { hfont, px, bold }
    }

    /// `size` is a WPF-style DIP em size.
    pub fn get(&mut self, size: f32, bold: bool) -> Font {
        let px = ((size * self.scale).round() as i32).max(8);
        if let Some(font) = self.fonts.get(&(px, bold)) {
            return *font;
        }
        let font = self.create("Segoe UI", size, bold);
        self.fonts.insert((px, bold), font);
        font
    }

    /// Monochrome icon glyphs (Segoe MDL2 Assets) for pin/lock/settings.
    pub fn get_icon(&mut self, size: f32) -> Font {
        let px = ((size * self.scale).round() as i32).max(8);
        if let Some(font) = self.icon_fonts.get(&px) {
            return *font;
        }
        let font = self.create("Segoe MDL2 Assets", size, false);
        self.icon_fonts.insert(px, font);
        font
    }
}

impl Drop for FontCache {
    fn drop(&mut self) {
        self.clear();
    }
}

struct GdiIcon {
    image: *mut GpBitmap,
    width: i32,
    height: i32,
    _pixels: Vec<u8>,
}

impl GdiIcon {
    fn from_png(bytes: &[u8]) -> Option<Self> {
        ensure_gdiplus();
        let image = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (width, height) = image.dimensions();
        if width == 0 || height == 0 {
            return None;
        }

        // Premultiplied BGRA for PixelFormat32bppPARGB.
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        for (index, pixel) in image.pixels().enumerate() {
            let alpha = pixel[3] as u32;
            let base = index * 4;
            pixels[base] = ((pixel[2] as u32 * alpha) / 255) as u8;
            pixels[base + 1] = ((pixel[1] as u32 * alpha) / 255) as u8;
            pixels[base + 2] = ((pixel[0] as u32 * alpha) / 255) as u8;
            pixels[base + 3] = pixel[3];
        }

        let mut bitmap: *mut GpBitmap = std::ptr::null_mut();
        let status = unsafe {
            GdipCreateBitmapFromScan0(
                width as i32,
                height as i32,
                (width * 4) as i32,
                0x000E_200B, // PixelFormat32bppPARGB
                Some(pixels.as_ptr()),
                &mut bitmap,
            )
        };
        if status.0 != 0 {
            return None;
        }

        Some(Self {
            image: bitmap,
            width: width as i32,
            height: height as i32,
            _pixels: pixels,
        })
    }
}

impl Drop for GdiIcon {
    fn drop(&mut self) {
        unsafe {
            let _ = GdipDisposeImage(self.image as *mut GpImage);
        }
    }
}

#[derive(Default)]
pub struct IconCache {
    icons: HashMap<String, Option<GdiIcon>>,
    attributes: *mut GpImageAttributes,
}

impl IconCache {
    fn attributes(&mut self) -> *mut GpImageAttributes {
        if self.attributes.is_null() {
            unsafe {
                let _ = GdipCreateImageAttributes(&mut self.attributes);
            }
        }
        self.attributes
    }

    pub fn draw(
        &mut self,
        surface: &Surface,
        key: &str,
        png: Option<&[u8]>,
        rect: RECT,
        constant_alpha: u8,
    ) -> bool {
        let (image, source_width, source_height) = {
            let entry = self
                .icons
                .entry(key.to_string())
                .or_insert_with(|| png.and_then(GdiIcon::from_png));

            match entry {
                Some(icon) => (icon.image, icon.width, icon.height),
                None => return false,
            }
        };

        let graphics = surface.graphics();
        unsafe {
            if constant_alpha >= 250 {
                let _ = GdipDrawImageRectRectI(
                    graphics,
                    image as *mut GpImage,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    0,
                    0,
                    source_width,
                    source_height,
                    Unit(2),
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                );
            } else {
                let attributes = self.attributes();
                if attributes.is_null() {
                    return false;
                }
                let mut matrix = ColorMatrix::default();
                matrix.m[0] = 1.0;
                matrix.m[6] = 1.0;
                matrix.m[12] = 1.0;
                matrix.m[18] = constant_alpha as f32 / 255.0;
                matrix.m[24] = 1.0;
                let _ = GdipSetImageAttributesColorMatrix(
                    attributes,
                    ColorAdjustType(1),
                    true,
                    &matrix,
                    std::ptr::null(),
                    ColorMatrixFlags(0),
                );
                let _ = GdipDrawImageRectRectI(
                    graphics,
                    image as *mut GpImage,
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    0,
                    0,
                    source_width,
                    source_height,
                    Unit(2),
                    attributes,
                    0,
                    std::ptr::null_mut(),
                );
            }
        }

        true
    }
}

impl Drop for IconCache {
    fn drop(&mut self) {
        unsafe {
            if !self.attributes.is_null() {
                let _ = GdipDisposeImageAttributes(self.attributes);
            }
        }
    }
}

#[cfg(test)]
mod centring_tests {
    use super::*;

    fn ink_bounds(surface: &Surface) -> Option<(i32, i32)> {
        let slice = unsafe {
            std::slice::from_raw_parts(
                surface.bits as *const u8,
                (surface.width * surface.height * 4) as usize,
            )
        };
        let mut top = i32::MAX;
        let mut bottom = i32::MIN;
        for y in 0..surface.height {
            for x in 0..surface.width {
                let base = ((y * surface.width + x) * 4) as usize;
                let sum = slice[base] as i32 + slice[base + 1] as i32 + slice[base + 2] as i32;
                if sum > 120 {
                    top = top.min(y);
                    bottom = bottom.max(y);
                }
            }
        }
        (top <= bottom).then_some((top, bottom))
    }

    /// Draws `text` centred in a `height`-tall box and returns how far its ink
    /// centre sits from the box centre (positive = low).
    fn centre_error(scale: f32, size: f32, height: i32, text: &str) -> f32 {
        let surface = Surface::new(240, 80).expect("surface");
        let mut fonts = FontCache::new(scale);
        surface.begin_frame();
        surface.clear(HUD);
        let rect = RECT {
            left: 0,
            top: 10,
            bottom: 10 + height,
            right: 240,
        };
        surface.text(
            text,
            rect,
            fonts.get(size, false),
            WHITE,
            TextOpts::centered(false),
        );
        let (top, bottom) = ink_bounds(&surface).expect("ink");
        let box_centre = (rect.top + rect.bottom) as f32 / 2.0;
        (top + bottom) as f32 / 2.0 - box_centre
    }

    #[test]
    fn cjk_labels_are_optically_centred() {
        // Heights mirror the real footer chips, buttons and coffee pill.
        for scale in [1.0f32, 1.25, 1.5] {
            for height in [29, 30, 33, 34, 40] {
                for size in [9.0f32, 10.0, 11.0, 12.0, 13.0, 14.0] {
                    for text in [
                        "\u{4e2d}\u{6587}",
                        "\u{53d6}\u{6d88}",
                        "\u{8bf7}\u{559d}\u{5496}\u{5561}",
                    ] {
                        let error = centre_error(scale, size, height, text);
                        assert!(
                            error.abs() <= 1.0,
                            "'{text}' at {size}px, {height}px box, scale {scale}: off centre by {error}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn latin_text_keeps_gdi_centring() {
        for height in [29, 33, 40] {
            for size in [10.0f32, 11.0, 12.0, 13.0] {
                let error = centre_error(1.0, size, height, "Cancel");
                assert!(
                    error.abs() <= 1.0,
                    "Cancel at {size}px: off centre by {error}"
                );
            }
        }
    }
}
