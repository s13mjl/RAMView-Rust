use ramview_core::algorithms::TreemapRectangle;
use ramview_core::i18n::{tr, Language};
use ramview_core::models::{
    format_bytes, ProcessMemoryInfo, SystemMemoryVisualState, APP_MODE_COMPACT_STRIP,
};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::IsZoomed;

use crate::app::RamViewApp;
use crate::hit::{HitId, HitRegion};
use crate::label;
use crate::layout;
use crate::render::{
    over, FontCache, IconCache, Rgb, Surface, TextOpts, ACCENT, ACCENT_CYAN, ACCENT_LIGHT,
    AMBER_BORDER, CHIP_BLUE, DANGER, GREEN, HUD, SKY, TEXT_MUTED, TEXT_MUTED_2, TEXT_PRIMARY,
    TEXT_SECONDARY, WHITE,
};
use crate::search::SearchField;
use crate::treemap::{key_for, AnimatedTreemap};
use crate::viewmodel::MainViewModel;

pub struct PaintCtx<'a> {
    pub surface: &'a Surface,
    pub scale: f32,
    pub fonts: &'a mut FontCache,
    pub icons: &'a mut IconCache,
    pub hits: &'a mut Vec<HitRegion>,
    pub vm: &'a MainViewModel,
    pub treemap: &'a AnimatedTreemap,
    pub hover: Option<HitId>,
    pub pressed: Option<HitId>,
    pub strip_scroll: i32,
    pub tooltip: Option<HitId>,
    pub cursor: POINT,
    pub keyboard_focus: Option<usize>,
    pub search: &'a mut SearchField,
    pub caret_on: bool,
    pub maximized: bool,
}

pub fn scale_px(scale: f32, dip: f32) -> i32 {
    (dip * scale).round() as i32
}

pub fn paint(app: &mut RamViewApp, surface: &Surface) {
    let tooltip = if app.tooltip_visible {
        app.hover.clone()
    } else {
        None
    };

    let mut hits: Vec<HitRegion> = Vec::new();
    let mut ctx = PaintCtx {
        surface,
        scale: app.scale,
        fonts: &mut app.fonts,
        icons: &mut app.icons,
        hits: &mut hits,
        vm: &app.vm,
        treemap: &app.treemap,
        hover: app.hover.clone(),
        pressed: app.pressed.clone(),
        strip_scroll: app.strip_scroll,
        tooltip,
        cursor: app.cursor,
        keyboard_focus: app.keyboard_box,
        search: &mut app.search,
        caret_on: app.caret_phase,
        maximized: unsafe { IsZoomed(app.hwnd).as_bool() },
    };

    paint_impl(&mut ctx);
    app.hits = hits;
}

fn paint_impl(ctx: &mut PaintCtx) {
    ctx.surface.begin_frame();
    ctx.surface.clear(HUD);

    let compact = ctx.vm.app_mode == APP_MODE_COMPACT_STRIP;
    let layout = layout::compute(
        ctx.surface.width,
        ctx.surface.height,
        ctx.scale,
        compact,
        ctx.vm.click_through,
    );

    paint_header(ctx, &layout);
    if let Some(banner) = layout.banner {
        paint_banner(ctx, banner);
    }
    paint_center(ctx, layout.center, compact);
    if let Some(bottom) = layout.bottom {
        paint_bottom(ctx, bottom);
    }
    let bounds = RECT {
        left: 0,
        top: 0,
        right: ctx.surface.width,
        bottom: ctx.surface.height,
    };
    paint_tooltip(ctx, bounds);
}

fn paint_header(ctx: &mut PaintCtx, layout: &layout::Layout) {
    let PaintCtx {
        surface,
        scale,
        fonts,
        hits,
        hover,
        pressed,
        vm,
        search,
        caret_on,
        maximized,
        ..
    } = ctx;
    let scale = *scale;
    let caret_on = *caret_on;
    let maximized = *maximized;

    let rect = layout.header;
    let center_y = (rect.top + rect.bottom) / 2;
    let s = |dip: f32| scale_px(scale, dip);

    // Pulse dot + glow
    let dot = s(9.0);
    let state_color = match vm.visual_state {
        SystemMemoryVisualState::Critical => DANGER,
        SystemMemoryVisualState::High => AMBER_BORDER,
        SystemMemoryVisualState::Normal => GREEN,
        SystemMemoryVisualState::Unknown => Rgb::new(0x9C, 0xA3, 0xAF),
    };
    surface.ellipse(
        RECT {
            left: rect.left - s(3.0),
            top: center_y - dot / 2 - s(3.0),
            right: rect.left + dot + s(3.0),
            bottom: center_y + dot / 2 + s(3.0),
        },
        over(HUD, GREEN, 0x22),
    );
    surface.ellipse(
        RECT {
            left: rect.left,
            top: center_y - dot / 2,
            right: rect.left + dot,
            bottom: center_y + dot / 2,
        },
        state_color,
    );

    // Title
    let title_font = fonts.get(14.0, true);
    let title = "RAM VIEW";
    surface.text(
        title,
        RECT {
            left: rect.left + s(17.0),
            top: rect.top,
            right: rect.left + s(200.0),
            bottom: rect.bottom,
        },
        title_font,
        TEXT_PRIMARY,
        TextOpts::left(false),
    );
    let mut x = rect.left + s(17.0) + surface.text_width(title, title_font) + s(12.0);

    // Window actions: compact/overlay, settings, coffee, minimize, maximize, close
    let total_width = s(6.0 * 28.0 + 5.0 * 4.0);
    let buttons_left = rect.right - total_width;

    // RAM counter card (hidden before the actions when space runs out).
    let summary = vm
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.summary_text())
        .unwrap_or_else(|| tr(vm.language, "Scanning RAM...", "正在扫描内存...").to_string());
    let usage = vm
        .snapshot
        .as_ref()
        .map(|snapshot| {
            let percentage = snapshot.system_memory_usage_percentage();
            match vm.language {
                Language::Chinese => format!("• 已用 {:.1}%", percentage),
                Language::English => format!("• {:.1}% Used", percentage),
            }
        })
        .unwrap_or_default();

    let summary_font = fonts.get(13.0, true);
    let usage_font = fonts.get(12.0, false);
    let summary_width = surface.text_width(&summary, summary_font);
    let usage_width = if usage.is_empty() {
        0
    } else {
        surface.text_width(&usage, usage_font) + s(6.0)
    };
    // Sparkline slot inside the RAM card, only when there are ≥2 samples.
    let history = &vm.memory_history;
    let spark_width = if history.len() >= 2 { s(56.0) } else { 0 };
    let spark_gap = if spark_width > 0 { s(8.0) } else { 0 };
    let card_height = s(32.0);
    let card = RECT {
        left: x,
        top: center_y - card_height / 2,
        right: x + summary_width + usage_width + spark_gap + spark_width + s(18.0),
        bottom: center_y + card_height / 2,
    };

    if card.right <= buttons_left - s(8.0) {
        surface.round_rect(
            card,
            s(8.0),
            Some(over(HUD, WHITE, 0x1C)),
            Some(over(HUD, WHITE, 0x30)),
        );

        let line_top = card.top + s(4.0);
        let line_bottom = line_top + s(18.0);
        surface.text(
            &summary,
            RECT {
                left: card.left + s(9.0),
                top: line_top,
                right: card.right - s(9.0),
                bottom: line_bottom,
            },
            summary_font,
            ACCENT_LIGHT,
            TextOpts::left(true),
        );
        if !usage.is_empty() {
            surface.text(
                &usage,
                RECT {
                    left: card.left + s(9.0) + summary_width + s(6.0),
                    top: line_top,
                    right: card.right - s(9.0),
                    bottom: line_bottom,
                },
                usage_font,
                TEXT_MUTED,
                TextOpts::left(false),
            );
        }

        let bar = RECT {
            left: card.left + s(9.0),
            top: card.bottom - s(7.0),
            right: card.right - s(9.0) - spark_gap - spark_width,
            bottom: card.bottom - s(4.0),
        };
        surface.fill(bar, over(HUD, WHITE, 0x25));
        let percentage = vm
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.system_memory_usage_percentage())
            .unwrap_or(0.0)
            .clamp(0.0, 100.0);
        if percentage > 0.0 {
            let width = ((bar.right - bar.left) as f64 * percentage / 100.0) as i32;
            if width > 0 {
                surface.fill(
                    RECT {
                        right: bar.left + width,
                        ..bar
                    },
                    ACCENT,
                );
            }
        }

        if spark_width > 0 {
            let spark = RECT {
                left: card.right - s(9.0) - spark_width,
                top: card.top + s(7.0),
                right: card.right - s(9.0),
                bottom: card.bottom - s(9.0),
            };
            paint_sparkline(surface, spark, history, ACCENT_LIGHT, scale);
        }
    }

    // Reserve the card slot even when the card is hidden, otherwise the search
    // field regains room and pops back out after the card disappears.
    x = card.right;

    // Window actions: compact/overlay, settings, coffee, minimize, maximize, close
    let actions = [
        (HitId::ToggleMode, "Toggle Compact Strip / Overlay Mode"),
        (HitId::Settings, "Settings & Preferences"),
        (HitId::Coffee, "Buy Me a Coffee / Support Developer"),
        (HitId::Minimize, "Minimize to System Tray"),
        (HitId::Maximize, "Maximize / Restore Window"),
        (HitId::CloseWindow, "Close (Minimizes to Tray)"),
    ];
    let button_top = center_y - s(14.0);

    for (index, (id, _)) in actions.iter().enumerate() {
        let button = RECT {
            left: buttons_left + s(index as f32 * 32.0),
            top: button_top,
            right: buttons_left + s(index as f32 * 32.0) + s(28.0),
            bottom: button_top + s(28.0),
        };
        let hovered = hover.as_ref() == Some(id);
        let is_pressed = pressed.as_ref() == Some(id);
        paint_glass_button(surface, scale, button, hovered, is_pressed);

        match index {
            0 => paint_compact_icon(surface, scale, button),
            1 => paint_glyph(
                surface,
                fonts,
                scale,
                button,
                "\u{E713}",
                12.0,
                TEXT_SECONDARY,
            ),
            2 => paint_coffee_icon(surface, scale, button),
            3 => paint_minimize_icon(surface, scale, button),
            4 => paint_glyph(
                surface,
                fonts,
                scale,
                button,
                if maximized { "\u{E923}" } else { "\u{E922}" },
                11.0,
                TEXT_SECONDARY,
            ),
            _ => paint_close_icon(surface, scale, button),
        }

        hits.push(HitRegion {
            rect: button,
            id: id.clone(),
        });
    }

    // Live search box (§13): hidden before the RAM card when the header is tight.
    let search_right = buttons_left - s(14.0);
    let search_width = s(220.0).min(search_right - x - s(14.0));
    let search_left = search_right - search_width;

    if search_width >= s(110.0) {
        let box_rect = RECT {
            left: search_left,
            top: center_y - s(14.0),
            right: search_right,
            bottom: center_y + s(14.0),
        };
        let radius = s(8.0);
        let background = over(HUD, WHITE, 0x20);
        let border = if search.focused {
            ACCENT
        } else {
            over(HUD, WHITE, 0x40)
        };

        if search.focused {
            let ring = RECT {
                left: box_rect.left - s(2.0),
                top: box_rect.top - s(2.0),
                right: box_rect.right + s(2.0),
                bottom: box_rect.bottom + s(2.0),
            };
            surface.round_rect_outline(
                ring,
                radius + s(2.0),
                over(HUD, ACCENT, 0x60),
                (1.5 * scale).max(1.0),
            );
        }

        surface.round_rect(box_rect, radius, Some(background), Some(border));

        // 1px glass sheen along the top edge.
        surface.fill(
            RECT {
                left: box_rect.left + s(10.0),
                top: box_rect.top + s(1.0),
                right: box_rect.right - s(10.0),
                bottom: box_rect.top + s(2.0),
            },
            over(HUD, WHITE, 0x2E),
        );

        let icon_color = if search.focused {
            ACCENT_LIGHT
        } else {
            Rgb::new(0x7C, 0x8A, 0xA0)
        };
        paint_search_icon(
            surface,
            scale,
            box_rect.left + s(10.0),
            center_y,
            icon_color,
        );

        paint_search_field(
            surface,
            fonts,
            search,
            caret_on,
            scale,
            box_rect,
            center_y,
            vm.language,
        );
    } else {
        // Not enough room: drop the search field but keep the card and actions.
        search.focused = false;
        search.box_rect = None;
    }
}

/// Draws the recent system-memory usage trend (up to the last 60 samples) inside `rect`.
fn paint_sparkline(surface: &Surface, rect: RECT, samples: &[f32], color: Rgb, scale: f32) {
    if samples.len() < 2 {
        return;
    }
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    if width < 4 || height < 4 {
        return;
    }
    let max_points = 60usize;
    let samples = if samples.len() > max_points {
        &samples[samples.len() - max_points..]
    } else {
        samples
    };

    let mut lo = samples.iter().copied().fold(f32::INFINITY, f32::min);
    let mut hi = samples.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if hi - lo < 10.0 {
        let mid = (hi + lo) / 2.0;
        lo = mid - 5.0;
        hi = mid + 5.0;
    }
    let span = (hi - lo).max(1.0);
    let last = (samples.len() - 1) as f32;

    let mut previous: Option<(f32, f32)> = None;
    for (index, value) in samples.iter().enumerate() {
        let x = rect.left as f32 + width as f32 * index as f32 / last;
        let normalized = ((value - lo) / span).clamp(0.0, 1.0);
        let y = rect.bottom as f32 - normalized * height as f32;
        if let Some((px, py)) = previous {
            surface.line_f32(px, py, x, y, color, (1.2 * scale).max(1.0));
        }
        previous = Some((x, y));
    }
}

fn paint_glass_button(surface: &Surface, scale: f32, rect: RECT, hovered: bool, pressed: bool) {
    let fill = if pressed {
        over(HUD, WHITE, 0x50)
    } else if hovered {
        over(HUD, WHITE, 0x38)
    } else {
        over(HUD, WHITE, 0x1F)
    };
    let border = if hovered {
        over(HUD, WHITE, 0x70)
    } else {
        over(HUD, WHITE, 0x30)
    };
    surface.round_rect(rect, scale_px(scale, 6.0), Some(fill), Some(border));
}

fn button_center(rect: RECT) -> (i32, i32) {
    ((rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2)
}

fn paint_compact_icon(surface: &Surface, scale: f32, rect: RECT) {
    let (cx, cy) = button_center(rect);
    let w = scale_px(scale, 11.0);
    let h = scale_px(scale, 10.0);
    let icon = RECT {
        left: cx - w / 2,
        top: cy - h / 2,
        right: cx - w / 2 + w,
        bottom: cy - h / 2 + h,
    };
    surface.round_rect(icon, 1, None, Some(TEXT_SECONDARY));
    surface.fill(
        RECT {
            left: icon.left + 1,
            top: icon.top + 1,
            right: icon.right - 1,
            bottom: cy,
        },
        TEXT_SECONDARY,
    );
}

fn paint_coffee_icon(surface: &Surface, scale: f32, rect: RECT) {
    let (cx, cy) = button_center(rect);
    let w = scale_px(scale, 9.0);
    let h = scale_px(scale, 8.0);
    let cup = RECT {
        left: cx - w / 2 - scale_px(scale, 1.0),
        top: cy - h / 2 + scale_px(scale, 1.0),
        right: cx - w / 2 + w,
        bottom: cy + h / 2 + scale_px(scale, 1.0),
    };
    surface.round_rect(cup, scale_px(scale, 2.0), Some(TEXT_SECONDARY), None);
    let handle = RECT {
        left: cup.right - scale_px(scale, 1.0),
        top: cup.top + scale_px(scale, 1.0),
        right: cup.right + scale_px(scale, 4.0),
        bottom: cup.bottom - scale_px(scale, 2.0),
    };
    surface.ellipse_outline(handle, TEXT_SECONDARY, scale_px(scale, 1.0).max(1));
    surface.line(
        cx,
        cup.top - scale_px(scale, 3.0),
        cx,
        cup.top - scale_px(scale, 1.0),
        TEXT_SECONDARY,
        scale_px(scale, 1.0).max(1),
    );
}

fn paint_minimize_icon(surface: &Surface, scale: f32, rect: RECT) {
    let cx = (rect.left as f32 + rect.right as f32) * 0.5;
    let cy = (rect.top as f32 + rect.bottom as f32) * 0.5;
    let half = scale_px(scale, 5.0) as f32;
    // +0.5 keeps a 1px horizontal stroke crisp instead of straddling two rows.
    surface.line_f32(
        cx - half,
        cy + 0.5,
        cx + half,
        cy + 0.5,
        TEXT_SECONDARY,
        (1.2 * scale).max(1.0),
    );
}

fn paint_close_icon(surface: &Surface, scale: f32, rect: RECT) {
    let cx = (rect.left as f32 + rect.right as f32) * 0.5;
    let cy = (rect.top as f32 + rect.bottom as f32) * 0.5;
    let half = scale_px(scale, 4.5) as f32;
    let width = (1.2 * scale).max(1.0);

    // Symmetric around the exact center with equal lengths and round caps.
    surface.line_f32(
        cx - half,
        cy - half,
        cx + half,
        cy + half,
        TEXT_SECONDARY,
        width,
    );
    surface.line_f32(
        cx - half,
        cy + half,
        cx + half,
        cy - half,
        TEXT_SECONDARY,
        width,
    );
}

fn paint_search_icon(surface: &Surface, scale: f32, left: i32, center_y: i32, color: Rgb) {
    let radius = scale_px(scale, 4.5);
    let stroke = (1.4 * scale).max(1.0);

    surface.ellipse_outline(
        RECT {
            left,
            top: center_y - radius,
            right: left + radius * 2,
            bottom: center_y + radius,
        },
        color,
        stroke.round().max(1.0) as i32,
    );

    surface.line_f32(
        (left + radius * 2 - 1) as f32,
        (center_y + radius - 1) as f32,
        (left + radius * 2 + 3) as f32,
        (center_y + radius + 3) as f32,
        color,
        stroke,
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_search_field(
    surface: &Surface,
    fonts: &mut FontCache,
    search: &mut SearchField,
    caret_on: bool,
    scale: f32,
    box_rect: RECT,
    center_y: i32,
    language: Language,
) {
    let s = |dip: f32| scale_px(scale, dip);
    let font = fonts.get(12.0, false);

    let text_left = box_rect.left + s(27.0);
    let text_right = box_rect.right - s(8.0);
    let text_area = RECT {
        left: text_left,
        top: box_rect.top,
        right: text_right,
        bottom: box_rect.bottom,
    };
    let area_width = (text_right - text_left).max(1);

    // Resolve a pending mouse click into the nearest caret position.
    if let Some(click_x) = search.pending_caret_x.take() {
        let target = click_x - text_left + search.scroll;
        let mut best = 0usize;
        let mut best_distance = i32::MAX;
        for (index, _) in search.text.char_indices() {
            let width = surface.text_width(&search.text[..index], font);
            let distance = (width - target).abs();
            if distance < best_distance {
                best_distance = distance;
                best = index;
            }
        }
        if (surface.text_width(&search.text, font) - target).abs() < best_distance {
            best = search.text.len();
        }
        search.caret = best;
    }

    let text_width = surface.text_width(&search.text, font);
    let composition_width = surface.text_width(&search.composition, font);
    let caret_offset = surface.text_width(&search.text[..search.caret], font) + composition_width;

    let max_scroll = (text_width + composition_width - area_width).max(0);
    if caret_offset - search.scroll > area_width {
        search.scroll = caret_offset - area_width;
    }
    if caret_offset - search.scroll < 0 {
        search.scroll = caret_offset;
    }
    search.scroll = search.scroll.clamp(0, max_scroll);

    search.box_rect = Some(box_rect);
    search.caret_x = text_left - search.scroll + caret_offset;

    let saved = surface.save();
    surface.clip(text_area);

    if search.text.is_empty() && search.composition.is_empty() && !search.focused {
        surface.text(
            tr(language, "Filter processes...", "搜索进程..."),
            text_area,
            font,
            Rgb::new(0x7C, 0x8A, 0xA0),
            TextOpts::left(false),
        );
    } else {
        if let Some((start, end)) = search.selection() {
            let start_x =
                text_left - search.scroll + surface.text_width(&search.text[..start], font);
            let end_x = text_left - search.scroll + surface.text_width(&search.text[..end], font);
            surface.fill(
                RECT {
                    left: start_x,
                    top: box_rect.top + s(5.0),
                    right: (end_x).max(start_x + 1),
                    bottom: box_rect.bottom - s(5.0),
                },
                over(HUD, ACCENT, 0x70),
            );
        }

        surface.text(
            &search.text,
            RECT {
                left: text_left - search.scroll,
                top: box_rect.top,
                right: text_right + text_width,
                bottom: box_rect.bottom,
            },
            font,
            WHITE,
            TextOpts::left(false),
        );

        if !search.composition.is_empty() {
            let composition_left = text_left - search.scroll + text_width;
            surface.text(
                &search.composition,
                RECT {
                    left: composition_left,
                    top: box_rect.top,
                    right: text_right + text_width + composition_width,
                    bottom: box_rect.bottom,
                },
                font,
                ACCENT_CYAN,
                TextOpts::left(false),
            );

            let underline_y = box_rect.bottom - s(7.0);
            surface.fill(
                RECT {
                    left: composition_left,
                    top: underline_y,
                    right: composition_left + composition_width,
                    bottom: underline_y + s(1.0).max(1),
                },
                ACCENT_CYAN,
            );
        }
    }

    if search.focused && caret_on {
        let caret_height = s(15.0);
        let top = center_y - caret_height / 2;
        surface.fill(
            RECT {
                left: search.caret_x,
                top,
                right: search.caret_x + s(1.0).max(1),
                bottom: top + caret_height,
            },
            WHITE,
        );
    }

    surface.restore(saved);
}

fn wrap_text(
    surface: &Surface,
    text: &str,
    font: crate::render::Font,
    max_width: i32,
    max_lines: usize,
) -> Vec<String> {
    if max_width <= 0 || max_lines == 0 {
        return Vec::new();
    }

    let mut lines = Vec::new();
    let mut remaining = text;

    while !remaining.is_empty() && lines.len() < max_lines {
        let mut fit = 0usize;
        let mut last_break = None;

        for (index, character) in remaining.char_indices() {
            let end = index + character.len_utf8();
            if surface.text_width(&remaining[..end], font) <= max_width {
                fit = end;
                if character == '\\' || character == '/' {
                    last_break = Some(end);
                }
            } else {
                break;
            }
        }

        if fit == 0 {
            fit = remaining
                .chars()
                .next()
                .map(|character| character.len_utf8())
                .unwrap_or(0);
        }

        let mut take = fit;
        if fit < remaining.len() {
            if let Some(break_at) = last_break {
                take = break_at;
            }
        }

        let mut line = remaining[..take].to_string();
        remaining = &remaining[take..];

        if lines.len() + 1 == max_lines && !remaining.is_empty() {
            while !line.is_empty() && surface.text_width(&format!("{}…", line), font) > max_width
            {
                line.pop();
            }
            line.push('…');
            remaining = "";
        }

        lines.push(line);
    }

    lines
}

fn paint_glyph(
    surface: &Surface,
    fonts: &mut FontCache,
    _scale: f32,
    rect: RECT,
    glyph: &str,
    size: f32,
    color: Rgb,
) {
    let font = fonts.get_icon(size);
    surface.text(glyph, rect, font, color, TextOpts::centered(false));
}

fn paint_banner(ctx: &mut PaintCtx, rect: RECT) {
    let scale = ctx.scale;
    let s = |dip: f32| scale_px(scale, dip);
    ctx.surface.round_rect(
        rect,
        s(6.0),
        Some(over(HUD, ACCENT, 0x30)),
        Some(over(HUD, ACCENT, 0x60)),
    );

    let font = ctx.fonts.get(11.0, false);
    let text = if ctx.vm.click_through {
        tr(
            ctx.vm.language,
            "Ghost (Click-Through) Mode Active: mouse clicks pass directly through to background apps. Press Ctrl+Shift+R or use tray icon to toggle.",
            "穿透（点击穿透）模式已启用：鼠标点击会直接穿透到后台应用。按 Ctrl+Shift+R 或使用托盘图标切换。",
        )
    } else {
        ""
    };

    let text_rect = RECT {
        left: rect.left + s(8.0),
        top: rect.top,
        right: rect.right - s(8.0),
        bottom: rect.bottom,
    };
    ctx.surface
        .text(text, text_rect, font, ACCENT_CYAN, TextOpts::centered(true));
}

fn paint_center(ctx: &mut PaintCtx, canvas: RECT, compact: bool) {
    if canvas.right - canvas.left < 2 || canvas.bottom - canvas.top < 2 {
        return;
    }

    if compact {
        paint_strip(ctx, canvas);
        return;
    }

    paint_treemap(ctx, canvas);

    if ctx.vm.selected_process.is_some() {
        paint_detail_modal(ctx, canvas);
    }
}

fn paint_treemap(ctx: &mut PaintCtx, canvas: RECT) {
    let PaintCtx {
        surface,
        scale,
        fonts,
        icons,
        hits,
        hover,
        treemap,
        vm,
        ..
    } = ctx;
    let scale = *scale;
    let labels = vm.selected_process.is_none();

    let saved = surface.save();
    surface.clip(canvas);

    for (index, entry) in treemap.boxes.iter().enumerate() {
        let rect = RECT {
            left: canvas.left + scale_px(scale, entry.current.left),
            top: canvas.top + scale_px(scale, entry.current.top),
            right: canvas.left + scale_px(scale, entry.current.right),
            bottom: canvas.top + scale_px(scale, entry.current.bottom),
        };
        if rect.right - rect.left < 2 || rect.bottom - rect.top < 2 {
            continue;
        }

        let id = HitId::Box(entry.key.clone());
        let hovered = hover.as_ref() == Some(&id);
        let keyboard_focused = ctx.keyboard_focus == Some(index);

        let saved_box = surface.save();
        // The outline is a 1px stroke centred on the box rect, so the clip has
        // to reach one pixel past it. Clipping to `rect` itself shaves off the
        // right and bottom stroke and every tile reads as sliced off there.
        surface.clip(RECT {
            left: rect.left - 1,
            top: rect.top - 1,
            right: rect.right + 1,
            bottom: rect.bottom + 1,
        });
        paint_treemap_box(
            surface,
            fonts,
            icons,
            scale,
            rect,
            &entry.item,
            entry.opacity,
            hovered,
            keyboard_focused,
            labels,
            vm.is_grouped,
        );
        surface.restore(saved_box);

        hits.push(HitRegion { rect, id });
    }

    surface.restore(saved);
}

#[allow(clippy::too_many_arguments)]
fn paint_treemap_box(
    surface: &Surface,
    fonts: &mut FontCache,
    icons: &mut IconCache,
    scale: f32,
    rect: RECT,
    item: &TreemapRectangle,
    opacity: f32,
    hovered: bool,
    keyboard_focused: bool,
    labels: bool,
    grouped: bool,
) {
    let s = |dip: f32| scale_px(scale, dip);
    let factor = opacity.clamp(0.0, 1.0);
    let text_alpha = (255.0 * factor).round().clamp(0.0, 255.0) as u8;

    let fill_alpha = if keyboard_focused {
        0x44u8 as f32
    } else if hovered {
        0x38u8 as f32
    } else {
        0x1F as f32
    } * factor;
    let border_alpha = if keyboard_focused {
        0xE0u8 as f32
    } else if hovered {
        0x80u8 as f32
    } else {
        0x35 as f32
    } * factor;

    let fill = over(HUD, WHITE, fill_alpha.round() as u8);
    let border = if keyboard_focused {
        over(fill, ACCENT, border_alpha.round() as u8)
    } else {
        over(fill, WHITE, border_alpha.round() as u8)
    };

    let box_width = rect.right - rect.left;
    let box_height = rect.bottom - rect.top;

    // A flat 6dip corner swallows a small box whole: the four arcs meet in the
    // middle and the rounded rect degenerates into a circle/pill, which reads
    // as a clipped block. Keep the corner proportional to the box instead.
    let radius = s(6.0).min(box_width.min(box_height) / 4).max(1);
    surface.round_rect(rect, radius, Some(fill), Some(border));

    // Padding follows the box size too, so a narrow box still has room for its
    // icon instead of giving up on everything inside.
    let pad_x = s(4.0).min(box_width / 6).max(1);
    let pad_y = s(3.0).min(box_height / 6).max(1);
    let inner = RECT {
        left: rect.left + pad_x,
        top: rect.top + pad_y,
        right: rect.right - pad_x,
        bottom: rect.bottom - pad_y,
    };
    if inner.right - inner.left < s(4.0) || inner.bottom - inner.top < s(6.0) {
        return;
    }

    // With the detail dialog open the treemap is only a dimmed backdrop, so
    // skip its per-box icons and text to keep those frames cheap.
    if !labels {
        return;
    }

    let process = &item.process;
    let width = inner.right - inner.left;
    let height = inner.bottom - inner.top;

    // Boxes are sized by memory share, so the least greedy processes end up
    // with very little room. `label::plan_labels` decides which label levels
    // fit, strictly by priority: icon -> badge -> name -> share -> size.

    // 1) Icon: shrinks a little before it disappears so tiny boxes stay
    // identifiable, and never gets rendered below a legible size.
    let icon_size = s(14.0).min(width).min(height);
    let icon_rect = RECT {
        left: inner.left,
        top: inner.top,
        right: inner.left + icon_size,
        bottom: inner.top + icon_size,
    };
    let has_icon = icon_size >= s(9.0)
        && icons.draw(
            surface,
            &icon_key(process),
            process.icon_png_bytes.as_deref(),
            icon_rect,
            text_alpha,
        );

    // 2) Instance badge: only meaningful while grouping is on, and never for a
    // lone instance (a group of one is just the process itself).
    let badge_font = fonts.get(9.0, true);
    let badge = if grouped && process.instance_count > 1 {
        Some(format!("×{}", process.instance_count))
    } else {
        None
    };
    let badge_width = badge
        .as_ref()
        .map(|text| surface.text_width(text, badge_font) + s(6.0))
        .unwrap_or(0);

    // Measure the remaining label pieces so the pure planner can decide.
    let name_font = fonts.get(if height < s(30.0) { 10.0 } else { 11.0 }, true);
    let name_width = surface.text_width(&process.process_name, name_font);
    let share_text = process.formatted_percentage();
    let share_font = fonts.get(10.0, false);
    let share_width = surface.text_width(&share_text, share_font);
    let size_text = process.formatted_memory();
    let size_font = fonts.get(13.0, true);
    let size_width = surface.text_width(&size_text, size_font);

    let plan = label::plan_labels(&label::LabelInput {
        width,
        height,
        icon_size,
        min_icon_size: s(9.0),
        min_width: s(4.0),
        min_height: s(6.0),
        icon_gap: s(4.0),
        has_icon,
        has_badge: badge.is_some(),
        badge_width,
        badge_gap: s(2.0),
        name_width,
        row_gap: s(2.0),
        share_row_height: s(15.0),
        size_row_height: s(16.0),
        share_width,
        size_width,
    });

    let text_left = inner.left
        + if plan.show_icon {
            icon_size + s(4.0)
        } else {
            0
        };

    // 3) Name: fills the remaining width of the icon row. A truncated "chrome..."
    // tells the user nothing inside a sliver of a box, so the name is shown
    // whole or not at all.
    let name_right = inner.right
        - if plan.show_badge {
            badge_width + s(2.0)
        } else {
            0
        };
    if plan.show_name {
        surface.text(
            &process.process_name,
            RECT {
                left: text_left,
                top: inner.top,
                right: name_right,
                bottom: inner.top + icon_size,
            },
            name_font,
            over(fill, TEXT_PRIMARY, text_alpha),
            TextOpts::left(false),
        );
    }

    if plan.show_badge {
        let badge = badge.unwrap_or_default();
        let badge_height = s(13.0).min(height);
        let badge_rect = RECT {
            left: inner.right - badge_width,
            top: inner.top,
            right: inner.right,
            bottom: inner.top + badge_height,
        };
        surface.round_rect(
            badge_rect,
            s(3.0),
            Some(over(fill, WHITE, (0x35u8 as f32 * factor).round() as u8)),
            None,
        );
        surface.text(
            &badge,
            badge_rect,
            badge_font,
            over(fill, Rgb::new(0xE5, 0xE7, 0xEB), text_alpha),
            TextOpts::centered(false),
        );
    }

    // 4) Tracked share and 5) absolute size need extra rows below the icon row.
    let details_top = inner.top + icon_size + s(2.0);
    let share_row_height = s(15.0);
    let size_row_height = s(16.0);

    if plan.show_size {
        surface.text(
            &size_text,
            RECT {
                left: inner.left,
                top: details_top,
                right: inner.right,
                bottom: details_top + size_row_height,
            },
            size_font,
            over(fill, TEXT_PRIMARY, text_alpha),
            TextOpts::left(true),
        );
        surface.text(
            &share_text,
            RECT {
                left: inner.left,
                top: details_top + size_row_height,
                right: inner.right,
                bottom: details_top + size_row_height + share_row_height,
            },
            share_font,
            over(fill, TEXT_MUTED, text_alpha),
            TextOpts::left(true),
        );
    } else if plan.show_share {
        surface.text(
            &share_text,
            RECT {
                left: inner.left,
                top: details_top,
                right: inner.right,
                bottom: details_top + share_row_height,
            },
            share_font,
            over(fill, TEXT_MUTED, text_alpha),
            TextOpts::left(true),
        );
    }
}

fn icon_key(process: &ProcessMemoryInfo) -> String {
    match process.executable_path.as_deref() {
        Some(path) if !path.is_empty() => path.to_lowercase(),
        _ => process.process_name.to_lowercase(),
    }
}

fn paint_strip(ctx: &mut PaintCtx, canvas: RECT) {
    let PaintCtx {
        surface,
        scale,
        fonts,
        icons,
        hits,
        hover,
        vm,
        strip_scroll,
        ..
    } = ctx;
    let scale = *scale;

    surface.round_rect(
        canvas,
        scale_px(scale, 8.0),
        Some(over(HUD, Rgb::new(0x0B, 0x0E, 0x14), 0x20)),
        None,
    );

    let inner = RECT {
        left: canvas.left + scale_px(scale, 3.0),
        top: canvas.top + scale_px(scale, 3.0),
        right: canvas.right - scale_px(scale, 3.0),
        bottom: canvas.bottom - scale_px(scale, 3.0),
    };
    if inner.right - inner.left < 2 || inner.bottom - inner.top < 2 {
        return;
    }

    let item_height = scale_px(scale, 32.0).min(inner.bottom - inner.top);
    let item_top = inner.top + ((inner.bottom - inner.top) - item_height) / 2;

    let name_font = fonts.get(11.0, true);
    let memory_font = fonts.get(10.0, false);

    let saved = surface.save();
    surface.clip(inner);

    let mut x = inner.left - *strip_scroll;

    for process in vm.processes.iter() {
        let name_width = surface.text_width(&process.process_name, name_font);
        let memory_width = surface.text_width(&process.formatted_memory(), memory_font);
        let item_width = scale_px(scale, 6.0)
            + scale_px(scale, 14.0)
            + scale_px(scale, 4.0)
            + name_width
            + scale_px(scale, 5.0)
            + memory_width
            + scale_px(scale, 6.0);

        let rect = RECT {
            left: x,
            top: item_top,
            right: x + item_width,
            bottom: item_top + item_height,
        };

        if rect.right > inner.left && rect.left < inner.right {
            let id = HitId::StripItem(process.process_id);
            let hovered = hover.as_ref() == Some(&id);

            let fill = if hovered {
                over(HUD, WHITE, 0x38)
            } else {
                over(HUD, WHITE, 0x1E)
            };
            let border = if hovered {
                over(HUD, WHITE, 0x80)
            } else {
                over(HUD, WHITE, 0x35)
            };

            surface.round_rect(rect, scale_px(scale, 5.0), Some(fill), Some(border));

            let icon_rect = RECT {
                left: rect.left + scale_px(scale, 6.0),
                top: rect.top + (item_height - scale_px(scale, 14.0)) / 2,
                right: rect.left + scale_px(scale, 20.0),
                bottom: rect.top
                    + (item_height - scale_px(scale, 14.0)) / 2
                    + scale_px(scale, 14.0),
            };
            icons.draw(
                surface,
                &icon_key(process),
                process.icon_png_bytes.as_deref(),
                icon_rect,
                255,
            );

            let text_top = rect.top;
            surface.text(
                &process.process_name,
                RECT {
                    left: icon_rect.right + scale_px(scale, 4.0),
                    top: text_top,
                    right: rect.right,
                    bottom: rect.bottom,
                },
                name_font,
                TEXT_PRIMARY,
                TextOpts::left(false),
            );
            surface.text(
                &process.formatted_memory(),
                RECT {
                    left: icon_rect.right
                        + scale_px(scale, 4.0)
                        + name_width
                        + scale_px(scale, 5.0),
                    top: text_top,
                    right: rect.right,
                    bottom: rect.bottom,
                },
                memory_font,
                ACCENT_CYAN,
                TextOpts::left(false),
            );

            hits.push(HitRegion { rect, id });
        }

        x += item_width + scale_px(scale, 4.0);
    }

    surface.restore(saved);
}

fn paint_bottom(ctx: &mut PaintCtx, rect: RECT) {
    let PaintCtx {
        surface,
        scale,
        fonts,
        hits,
        hover,
        vm,
        ..
    } = ctx;
    let scale = *scale;
    let s = |dip: f32| scale_px(scale, dip);
    let center_y = (rect.top + rect.bottom) / 2;

    let chip_font = fonts.get(11.0, false);
    let chip_font_bold = fonts.get(11.0, true);

    let lang = vm.language;
    let presets: [(&str, &'static str); 4] = [
        (tr(lang, "All", "全部"), "All"),
        (tr(lang, "Apps", "应用"), "Apps"),
        (tr(lang, "System", "系统"), "System"),
        (tr(lang, "Highest", "最高"), "Highest"),
    ];

    // Right-side toggles keep priority; filter chips hide when space is tight.
    let toggle_font = fonts.get(11.0, false);
    let group_label = tr(lang, "Group", "分组");
    let pin_label = tr(lang, "Pin", "置顶");
    let ghost_label = tr(lang, "Ghost", "穿透");
    let group_width = surface.text_width(group_label, toggle_font) + s(16.0);
    let pin_text_width = surface.text_width(pin_label, toggle_font);
    let pin_width = s(11.0) + s(3.0) + pin_text_width + s(16.0);
    let ghost_width = surface.text_width(ghost_label, toggle_font) + s(16.0);
    let lock_width = s(11.0) + s(16.0);
    let gap = s(5.0);
    let total = group_width + pin_width + ghost_width + lock_width + gap * 3;

    let mut chips_total = 0;
    for (label, _) in presets {
        chips_total += surface
            .text_width(label, chip_font)
            .max(surface.text_width(label, chip_font_bold))
            + s(24.0);
    }
    let show_chips = rect.left + chips_total <= rect.right - total - s(10.0);

    let mut x = rect.left;

    for (label, preset) in presets {
        if !show_chips {
            break;
        }
        let width = surface
            .text_width(label, chip_font)
            .max(surface.text_width(label, chip_font_bold))
            + s(20.0);
        let height = s(21.0);
        let chip = RECT {
            left: x,
            top: center_y - height / 2,
            right: x + width,
            bottom: center_y + height / 2,
        };

        let selected = vm.filter_preset == preset;
        let id = HitId::Chip(preset);
        let hovered = hover.as_ref() == Some(&id);

        let fill = if selected {
            CHIP_BLUE
        } else {
            over(HUD, WHITE, 0x14)
        };
        let border = if selected {
            ACCENT_LIGHT
        } else if hovered {
            over(HUD, WHITE, 0x70)
        } else {
            over(HUD, WHITE, 0x25)
        };
        let color = if selected { WHITE } else { TEXT_MUTED };

        surface.round_rect(chip, s(12.0), Some(fill), Some(border));
        surface.text(
            label,
            chip,
            if selected { chip_font_bold } else { chip_font },
            color,
            TextOpts::centered(false),
        );

        hits.push(HitRegion { rect: chip, id });
        x += width + s(4.0);
    }

    let middle_left = x;

    // Right toggles: Group, Pin, Ghost, Lock
    let mut bx = rect.right - total;

    let toggles = [
        (HitId::ToggleGroup, group_label, vm.is_grouped, 0u8),
        (HitId::TogglePin, pin_label, vm.always_on_top, 1),
        (HitId::ToggleGhost, ghost_label, vm.click_through, 2),
        (HitId::ToggleLock, "", vm.lock_position, 3),
    ];

    for (id, label, checked, kind) in toggles {
        let width = match kind {
            0 => group_width,
            1 => pin_width,
            2 => ghost_width,
            _ => lock_width,
        };
        let height = s(22.0);
        let toggle = RECT {
            left: bx,
            top: center_y - height / 2,
            right: bx + width,
            bottom: center_y + height / 2,
        };

        let hovered = hover.as_ref() == Some(&id);
        let fill = if checked {
            ACCENT
        } else {
            over(HUD, WHITE, 0x15)
        };
        let border = if checked {
            ACCENT_LIGHT
        } else if hovered {
            over(HUD, WHITE, 0x80)
        } else {
            over(HUD, WHITE, 0x25)
        };
        let color = if checked { WHITE } else { TEXT_SECONDARY };

        surface.round_rect(toggle, s(5.0), Some(fill), Some(border));

        match kind {
            0 => surface.text(label, toggle, toggle_font, color, TextOpts::centered(false)),
            1 => {
                let icon_font = fonts.get_icon(11.0);
                surface.text(
                    "\u{E718}",
                    RECT {
                        left: toggle.left + s(8.0),
                        top: toggle.top,
                        right: toggle.left + s(19.0),
                        bottom: toggle.bottom,
                    },
                    icon_font,
                    color,
                    TextOpts::centered(false),
                );
                surface.text(
                    label,
                    RECT {
                        left: toggle.left + s(22.0),
                        top: toggle.top,
                        right: toggle.right - s(8.0),
                        bottom: toggle.bottom,
                    },
                    toggle_font,
                    color,
                    TextOpts::left(false),
                );
            }
            2 => surface.text(label, toggle, toggle_font, color, TextOpts::centered(false)),
            _ => {
                let icon_font = fonts.get_icon(11.0);
                surface.text(
                    "\u{E72E}",
                    toggle,
                    icon_font,
                    color,
                    TextOpts::centered(false),
                );
            }
        }

        hits.push(HitRegion { rect: toggle, id });
        bx += width + gap;
    }

    let status_left = middle_left + s(4.0);
    let status_right = (rect.right - total) - s(4.0);
    if status_right > status_left {
        let status_font = fonts.get(11.0, false);
        surface.text(
            &vm.status_message,
            RECT {
                left: status_left,
                top: rect.top,
                right: status_right,
                bottom: rect.bottom,
            },
            status_font,
            TEXT_MUTED,
            TextOpts::centered(true),
        );
    }
}

fn paint_detail_modal(ctx: &mut PaintCtx, canvas: RECT) {
    let scale = ctx.scale;
    let s = |dip: f32| scale_px(scale, dip);

    // Dim the treemap behind the dialog without hiding it.
    ctx.surface.fill_alpha(canvas, Rgb::new(0, 0, 0), 0x66);
    ctx.hits.push(HitRegion {
        rect: canvas,
        id: HitId::Blocked,
    });

    let Some(process) = ctx.vm.selected_process.clone() else {
        return;
    };
    let lang = ctx.vm.language;

    let card_width = s(380.0).min(canvas.right - canvas.left - s(8.0));
    let card_height = s(276.0).min(canvas.bottom - canvas.top - s(8.0));
    if card_width < s(80.0) || card_height < s(80.0) {
        return;
    }
    let card = RECT {
        left: (canvas.left + canvas.right) / 2 - card_width / 2,
        top: (canvas.top + canvas.bottom) / 2 - card_height / 2,
        right: (canvas.left + canvas.right) / 2 + card_width / 2,
        bottom: (canvas.top + canvas.bottom) / 2 + card_height / 2,
    };
    let card_bg = Rgb::new(0x0B, 0x0F, 0x19);
    ctx.surface.round_rect(
        card,
        s(12.0),
        Some(card_bg),
        Some(over(card_bg, WHITE, 0x40)),
    );

    let inner = RECT {
        left: card.left + s(18.0),
        top: card.top + s(18.0),
        right: card.right - s(18.0),
        bottom: card.bottom - s(18.0),
    };

    let icon_size = s(28.0);
    let icon_rect = RECT {
        left: inner.left,
        top: inner.top,
        right: inner.left + icon_size,
        bottom: inner.top + icon_size,
    };
    ctx.icons.draw(
        ctx.surface,
        &icon_key(&process),
        process.icon_png_bytes.as_deref(),
        icon_rect,
        255,
    );

    let name_font = ctx.fonts.get(16.0, true);
    let name_left = icon_rect.right + s(10.0);
    ctx.surface.text(
        &process.process_name,
        RECT {
            left: name_left,
            top: inner.top,
            right: inner.right - s(30.0),
            bottom: inner.top + s(22.0),
        },
        name_font,
        WHITE,
        TextOpts::left(true),
    );

    let pid_font = ctx.fonts.get(11.0, false);
    let pid_text = format!("PID: {}", process.process_id);
    let pid_width = ctx.surface.text_width(&pid_text, pid_font);
    let pid_row = RECT {
        left: name_left,
        top: inner.top + s(22.0),
        right: inner.right,
        bottom: inner.top + s(38.0),
    };
    ctx.surface.text(
        &pid_text,
        RECT {
            right: name_left + pid_width + s(4.0),
            ..pid_row
        },
        pid_font,
        TEXT_MUTED,
        TextOpts::left(false),
    );
    ctx.surface.text(
        &match lang {
            Language::Chinese => format!("• {} 个实例", process.instance_count),
            Language::English => format!("• {} instances", process.instance_count),
        },
        RECT {
            left: name_left + pid_width + s(6.0),
            ..pid_row
        },
        pid_font,
        ACCENT_LIGHT,
        TextOpts::left(false),
    );

    let close_button = RECT {
        left: inner.right - s(26.0),
        top: inner.top,
        right: inner.right,
        bottom: inner.top + s(26.0),
    };
    let close_hovered = ctx.hover.as_ref() == Some(&HitId::ModalClose);
    paint_glass_on(
        ctx.surface,
        ctx.scale,
        close_button,
        card_bg,
        close_hovered,
        false,
    );
    paint_close_icon(ctx.surface, ctx.scale, close_button);
    ctx.hits.push(HitRegion {
        rect: close_button,
        id: HitId::ModalClose,
    });

    let details_top = inner.top + icon_size + s(14.0);
    let details = RECT {
        left: inner.left,
        top: details_top,
        right: inner.right,
        bottom: (inner.bottom - s(26.0) - s(14.0)).max(details_top + s(64.0)),
    };
    ctx.surface.round_rect(
        details,
        s(8.0),
        Some(over(card_bg, WHITE, 0x14)),
        Some(over(card_bg, WHITE, 0x20)),
    );

    let row_left = details.left + s(12.0);
    let row_right = details.right - s(12.0);
    let label_font = ctx.fonts.get(12.0, false);
    let value_font = ctx.fonts.get(13.0, true);
    let mut row_top = details.top + s(9.0);

    ctx.surface.text(
        tr(lang, "Working Set (RAM):", "内存占用 (RAM)："),
        RECT {
            left: row_left,
            top: row_top,
            right: row_right,
            bottom: row_top + s(18.0),
        },
        label_font,
        TEXT_MUTED,
        TextOpts::left(false),
    );
    ctx.surface.text(
        &process.formatted_memory(),
        RECT {
            left: row_left,
            top: row_top,
            right: row_right,
            bottom: row_top + s(18.0),
        },
        value_font,
        SKY,
        TextOpts::right(false),
    );

    row_top += s(20.0);
    ctx.surface.text(
        tr(lang, "Private Bytes:", "私有字节："),
        RECT {
            left: row_left,
            top: row_top,
            right: row_right,
            bottom: row_top + s(18.0),
        },
        label_font,
        TEXT_MUTED,
        TextOpts::left(false),
    );
    ctx.surface.text(
        &format_bytes(process.private_bytes),
        RECT {
            left: row_left,
            top: row_top,
            right: row_right,
            bottom: row_top + s(18.0),
        },
        value_font,
        SKY,
        TextOpts::right(false),
    );

    row_top += s(20.0);
    ctx.surface.text(
        tr(lang, "Tracked Share:", "占比："),
        RECT {
            left: row_left,
            top: row_top,
            right: row_right,
            bottom: row_top + s(18.0),
        },
        label_font,
        TEXT_MUTED,
        TextOpts::left(false),
    );
    ctx.surface.text(
        &process.formatted_percentage(),
        RECT {
            left: row_left,
            top: row_top,
            right: row_right,
            bottom: row_top + s(18.0),
        },
        ctx.fonts.get(12.0, true),
        Rgb::new(0xF1, 0xF5, 0xF9),
        TextOpts::right(false),
    );

    if let Some(path) = &process.executable_path {
        row_top += s(18.0);
        let path_font = ctx.fonts.get(11.0, false);
        let path_label = tr(lang, "Path:", "路径：");
        let path_left = row_left + ctx.surface.text_width(path_label, path_font) + s(6.0);
        let lines = wrap_text(ctx.surface, path, path_font, row_right - path_left, 2);

        ctx.surface.text(
            path_label,
            RECT {
                left: row_left,
                top: row_top,
                right: path_left,
                bottom: row_top + s(16.0),
            },
            path_font,
            TEXT_MUTED,
            TextOpts::left(false),
        );

        for (index, line) in lines.iter().enumerate() {
            let top = row_top + s(14.0) * index as i32;
            ctx.surface.text(
                line,
                RECT {
                    left: path_left,
                    top,
                    right: row_right,
                    bottom: top + s(14.0),
                },
                path_font,
                Rgb::new(0xCB, 0xD5, 0xE1),
                TextOpts::left(false),
            );
        }
    }

    // Actions: Open Folder, Copy Info, End Process
    let actions_top = inner.bottom - s(26.0);
    let action_font = ctx.fonts.get(11.0, false);

    let end_label = tr(lang, "End Process", "结束进程");
    let end_width = ctx.surface.text_width(end_label, action_font) + s(20.0);
    let end_rect = RECT {
        left: inner.right - end_width,
        top: actions_top,
        right: inner.right,
        bottom: actions_top + s(26.0),
    };
    let end_hovered = ctx.hover.as_ref() == Some(&HitId::ModalEnd);
    ctx.surface.round_rect(
        end_rect,
        s(6.0),
        Some(over(card_bg, DANGER, if end_hovered { 0x70 } else { 0x50 })),
        Some(DANGER),
    );
    ctx.surface.text(
        end_label,
        end_rect,
        action_font,
        WHITE,
        TextOpts::centered(false),
    );
    ctx.hits.push(HitRegion {
        rect: end_rect,
        id: HitId::ModalEnd,
    });

    let copy_label = tr(lang, "Copy Info", "复制信息");
    let copy_width = ctx.surface.text_width(copy_label, action_font) + s(20.0);
    let copy_rect = RECT {
        left: end_rect.left - s(6.0) - copy_width,
        top: actions_top,
        right: end_rect.left - s(6.0),
        bottom: actions_top + s(26.0),
    };
    let copy_hovered = ctx.hover.as_ref() == Some(&HitId::ModalCopy);
    paint_glass_on(
        ctx.surface,
        ctx.scale,
        copy_rect,
        card_bg,
        copy_hovered,
        false,
    );
    ctx.surface.text(
        copy_label,
        copy_rect,
        action_font,
        TEXT_PRIMARY,
        TextOpts::centered(false),
    );
    ctx.hits.push(HitRegion {
        rect: copy_rect,
        id: HitId::ModalCopy,
    });

    if process.executable_path.is_some() {
        let open_label = tr(lang, "Open Folder", "打开文件夹");
        let open_width = ctx.surface.text_width(open_label, action_font) + s(20.0);
        let open_rect = RECT {
            left: inner.left,
            top: actions_top,
            right: inner.left + open_width,
            bottom: actions_top + s(26.0),
        };
        let open_hovered = ctx.hover.as_ref() == Some(&HitId::ModalOpen);
        paint_glass_on(
            ctx.surface,
            ctx.scale,
            open_rect,
            card_bg,
            open_hovered,
            false,
        );
        ctx.surface.text(
            open_label,
            open_rect,
            action_font,
            TEXT_PRIMARY,
            TextOpts::centered(false),
        );
        ctx.hits.push(HitRegion {
            rect: open_rect,
            id: HitId::ModalOpen,
        });
    }
}

fn paint_glass_on(
    surface: &Surface,
    scale: f32,
    rect: RECT,
    base: Rgb,
    hovered: bool,
    pressed: bool,
) {
    let fill = if pressed {
        over(base, WHITE, 0x50)
    } else if hovered {
        over(base, WHITE, 0x38)
    } else {
        over(base, WHITE, 0x1F)
    };
    let border = if hovered {
        over(base, WHITE, 0x70)
    } else {
        over(base, WHITE, 0x30)
    };
    surface.round_rect(rect, scale_px(scale, 6.0), Some(fill), Some(border));
}

struct TooltipLine {
    text: String,
    size: f32,
    bold: bool,
    color: Rgb,
}

fn tooltip_lines(vm: &MainViewModel, id: &HitId, maximized: bool) -> Vec<TooltipLine> {
    let process = match id {
        HitId::Box(key) => vm.processes.iter().find(|p| &key_for(p) == key),
        HitId::StripItem(pid) => vm.processes.iter().find(|p| p.process_id == *pid),
        _ => None,
    };

    if let Some(process) = process {
        return vec![
            TooltipLine {
                text: process.process_name.clone(),
                size: 13.0,
                bold: true,
                color: WHITE,
            },
            TooltipLine {
                text: format!(
                    "{}: {}",
                    tr(vm.language, "RAM", "内存"),
                    process.formatted_memory()
                ),
                size: 12.0,
                bold: false,
                color: ACCENT_CYAN,
            },
            TooltipLine {
                text: format!(
                    "{}: {}",
                    tr(vm.language, "Tracked Share", "占比"),
                    process.formatted_percentage()
                ),
                size: 11.0,
                bold: false,
                color: TEXT_MUTED_2,
            },
            TooltipLine {
                text: format!("PID: {}", process.process_id),
                size: 11.0,
                bold: false,
                color: TEXT_MUTED_2,
            },
            TooltipLine {
                text: format!(
                    "{}: {}",
                    tr(vm.language, "Instances", "实例数"),
                    process.instance_count
                ),
                size: 11.0,
                bold: false,
                color: TEXT_MUTED_2,
            },
        ];
    }

    let lang = vm.language;
    let text = match id {
        HitId::ToggleMode => tr(
            lang,
            "Toggle Compact Strip / Overlay Mode",
            "切换紧凑条 / 悬浮模式",
        ),
        HitId::Settings => tr(lang, "Settings & Preferences", "设置与偏好"),
        HitId::Coffee => tr(
            lang,
            "Buy Me a Coffee / Support Developer",
            "请喝咖啡 / 支持开发者",
        ),
        HitId::Minimize => tr(lang, "Minimize to Taskbar", "最小化到任务栏"),
        HitId::Maximize => {
            if maximized {
                tr(lang, "Restore Down", "还原窗口")
            } else {
                tr(lang, "Maximize Window", "最大化窗口")
            }
        }
        HitId::CloseWindow => tr(lang, "Close (Minimizes to Tray)", "关闭（最小化到托盘）"),
        HitId::ToggleGroup => tr(
            lang,
            "Toggle process grouping (aggregates chrome instances, etc.)",
            "切换进程分组（合并 Chrome 等进程的多个实例）",
        ),
        HitId::TogglePin => tr(lang, "Pin as Always on Top HUD", "置顶显示（HUD 悬浮）"),
        HitId::ToggleGhost => tr(
            lang,
            "Toggle click-through mode (transparent to mouse)",
            "切换点击穿透模式（鼠标可穿透）",
        ),
        HitId::ToggleLock => tr(
            lang,
            "Lock overlay position (prevents moving/dragging)",
            "锁定窗口位置（禁止移动/拖动）",
        ),
        _ => return Vec::new(),
    };

    vec![TooltipLine {
        text: text.to_string(),
        size: 11.0,
        bold: false,
        color: TEXT_PRIMARY,
    }]
}

fn paint_tooltip(ctx: &mut PaintCtx, canvas: RECT) {
    let Some(id) = ctx.tooltip.clone() else {
        return;
    };
    let lines = tooltip_lines(ctx.vm, &id, ctx.maximized);
    if lines.is_empty() {
        return;
    }

    let scale = ctx.scale;
    let s = |dip: f32| scale_px(scale, dip);
    let padding = s(8.0);
    let gap = s(2.0);

    let mut width = 0;
    let mut height = padding * 2;
    let mut measured: Vec<(String, crate::render::Font, Rgb, i32)> = Vec::new();

    for (index, line) in lines.iter().enumerate() {
        let font = ctx.fonts.get(line.size, line.bold);
        let line_width = ctx.surface.text_width(&line.text, font);
        let line_height = ctx.surface.text_height(font);
        width = width.max(line_width);
        height += line_height;
        if index + 1 < lines.len() {
            height += gap;
        }
        measured.push((line.text.clone(), font, line.color, line_height));
    }

    width += padding * 2;
    let max_width = canvas.right - canvas.left;
    let max_height = canvas.bottom - canvas.top;
    if width > max_width {
        width = max_width;
    }
    if height > max_height {
        height = max_height;
    }

    let x = (ctx.cursor.x + s(14.0))
        .min(canvas.right - width - s(4.0))
        .max(canvas.left + s(4.0));
    let y = (ctx.cursor.y + s(18.0))
        .min(canvas.bottom - height - s(4.0))
        .max(canvas.top + s(4.0));

    let tooltip = RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    };
    let background = Rgb::new(0x12, 0x16, 0x22);
    ctx.surface.round_rect(
        tooltip,
        s(6.0),
        Some(background),
        Some(over(background, WHITE, 0x50)),
    );

    let saved = ctx.surface.save();
    ctx.surface.clip(tooltip);

    let mut top = tooltip.top + padding;
    for (text, font, color, line_height) in measured {
        ctx.surface.text(
            &text,
            RECT {
                left: tooltip.left + padding,
                top,
                right: tooltip.right - padding,
                bottom: top + line_height,
            },
            font,
            color,
            TextOpts::left(false),
        );
        top += line_height + gap;
    }

    ctx.surface.restore(saved);
}

/// Off-screen render probe. Runs the real treemap paint into a DIB and writes
/// PNGs to the temp directory, so tile geometry/outlines can be checked by eye
/// (or by pixel sampling) without launching the window.
///
/// `cargo test --bin RAMView render_probe -- --ignored --nocapture`
#[cfg(test)]
mod render_probe {
    use super::*;
    use ramview_core::models::AppSettings;
    use std::sync::Arc;

    fn render(scale: f32, canvas_w: i32, canvas_h: i32, count: i32, name: &str) {
        let settings = AppSettings::default();
        let mut vm = MainViewModel::new(&settings);
        vm.processes = Arc::new(
            (0..count)
                .map(|i| {
                    let mb = 4096 - (i as i64 * (4096 / count as i64).max(1));
                    let mut process =
                        ProcessMemoryInfo::new(i as u32, format!("process{i}"), mb * 1024 * 1024);
                    process.percentage_of_tracked = mb as f64 / 90_000.0 * 100.0;
                    process
                })
                .collect(),
        );
        vm.canvas_width = canvas_w as f64 / scale as f64;
        vm.canvas_height = canvas_h as f64 / scale as f64;
        vm.recalculate_treemap_layout(&settings);

        let mut treemap = AnimatedTreemap::new();
        treemap.sync(&vm.treemap_items, 0.0);
        // Jump past the fade-in, otherwise every box paints at opacity 0.
        treemap.update(1.0);

        let surface = Surface::new(canvas_w, canvas_h).expect("offscreen surface");
        surface.begin_frame();
        surface.clear(HUD);

        let mut fonts = FontCache::new(scale);
        let mut icons = IconCache::default();
        let mut hits = Vec::new();
        let mut search = SearchField::default();
        let mut ctx = PaintCtx {
            surface: &surface,
            scale,
            fonts: &mut fonts,
            icons: &mut icons,
            hits: &mut hits,
            vm: &vm,
            treemap: &treemap,
            hover: None,
            pressed: None,
            strip_scroll: 0,
            tooltip: None,
            cursor: POINT { x: 0, y: 0 },
            keyboard_focus: None,
            search: &mut search,
            caret_on: true,
            maximized: false,
        };
        paint_treemap(
            &mut ctx,
            RECT {
                left: 0,
                top: 0,
                right: canvas_w,
                bottom: canvas_h,
            },
        );

        let path = std::env::temp_dir().join(format!("ramview-treemap-{name}.png"));
        assert!(surface.save_png(&path), "wrote {}", path.display());
        println!("wrote {}", path.display());
    }

    #[test]
    #[ignore = "visual check, writes PNGs to the temp directory"]
    fn render_probe() {
        render(1.25, 560, 300, 45, "wide");
        render(1.25, 152, 149, 49, "grid");
    }
}
