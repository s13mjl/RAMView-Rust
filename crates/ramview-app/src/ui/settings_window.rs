use ramview_core::i18n::{tr, Language};
use ramview_core::models::AppSettings;
use windows::Win32::Foundation::RECT;

use crate::app::RamViewApp;
use crate::hit::{HitId, HitRegion};
use crate::render::{
    over, Rgb, Surface, TextOpts, ACCENT, ACCENT_LIGHT, AMBER, AMBER_BORDER, HUD, TEXT_MUTED,
    TEXT_PRIMARY, WHITE,
};

const CARD: Rgb = Rgb::new(0x0F, 0x17, 0x2A);
const LABEL: Rgb = Rgb::new(0xE2, 0xE8, 0xF0);
pub(crate) const SPONSOR_QR_PNG: &[u8] = include_bytes!("../../../../assets/sponsor.png");

#[derive(Clone)]
pub struct SettingsForm {
    pub refresh_seconds: f64,
    pub window_opacity: f64,
    pub anti_dominance: f64,
    pub always_on_top: bool,
    pub click_through: bool,
    pub lock_position: bool,
    pub is_grouped: bool,
    pub show_system: bool,
    pub start_with_windows: bool,
    pub memory_alerts: bool,
    pub high_threshold: f64,
    pub critical_threshold: f64,
    pub language: Language,
}

impl SettingsForm {
    pub fn from_settings(
        settings: &AppSettings,
        startup_enabled: bool,
        language: Language,
    ) -> Self {
        Self {
            refresh_seconds: (settings.refresh_interval_ms as f64 / 1000.0).clamp(0.1, 600.0),
            window_opacity: settings.window_opacity,
            anti_dominance: settings.anti_dominance_max_area_share,
            always_on_top: settings.always_on_top,
            click_through: settings.click_through,
            lock_position: settings.lock_position,
            is_grouped: settings.is_grouped,
            show_system: settings.show_system_processes,
            start_with_windows: startup_enabled,
            memory_alerts: settings.memory_alerts_enabled,
            high_threshold: settings.high_memory_threshold_percent,
            critical_threshold: settings.critical_memory_threshold_percent,
            language,
        }
    }
}

struct Geometry {
    body: RECT,
    content_top: i32,
    footer: RECT,
}

fn s(scale: f32, dip: f32) -> i32 {
    (dip * scale).round() as i32
}

/// Renders a seconds value with at most one decimal (0.1s granularity).
pub fn format_seconds(value: f64) -> String {
    let tenths = (value * 10.0).round() / 10.0;
    if (tenths - tenths.round()).abs() < 1e-9 {
        format!("{:.0}", tenths)
    } else {
        format!("{:.1}", tenths)
    }
}

fn geometry(scale: f32, width: i32, height: i32, scroll: i32) -> Geometry {
    let pad = s(scale, 20.0);
    let header_bottom = pad + s(scale, 26.0);
    let body = RECT {
        left: pad,
        top: header_bottom + s(scale, 16.0),
        right: width - pad,
        bottom: height - pad - s(scale, 26.0) - s(scale, 16.0),
    };
    let footer = RECT {
        left: pad,
        top: height - pad - s(scale, 26.0),
        right: width - pad,
        bottom: height - pad,
    };

    Geometry {
        body,
        content_top: body.top - scroll,
        footer,
    }
}

fn slider_track(scale: f32, body: &RECT, content_top: i32, index: u8) -> RECT {
    let row_top = content_top + s(scale, 54.0) * index as i32;
    RECT {
        left: body.left,
        top: row_top + s(scale, 20.0),
        right: body.right - s(scale, 60.0),
        bottom: row_top + s(scale, 23.0),
    }
}

fn slider_label_rect(scale: f32, body: &RECT, content_top: i32, index: u8) -> RECT {
    let row_top = content_top + s(scale, 54.0) * index as i32;
    RECT {
        left: body.left,
        top: row_top,
        right: body.right,
        bottom: row_top + s(scale, 18.0),
    }
}

fn interval_rect(scale: f32, body: &RECT, content_top: i32) -> RECT {
    RECT {
        left: body.left,
        top: content_top + s(scale, 22.0),
        right: body.left + s(scale, 96.0),
        bottom: content_top + s(scale, 46.0),
    }
}

fn checkbox_rect(scale: f32, body: &RECT, content_top: i32, index: u8) -> RECT {
    let base = content_top + s(scale, 54.0) * 3 + s(scale, 4.0);
    let row_top = base + s(scale, 26.0) * index as i32;
    RECT {
        left: body.left,
        top: row_top,
        right: body.right,
        bottom: row_top + s(scale, 22.0),
    }
}

fn thresholds_base(scale: f32, content_top: i32) -> i32 {
    content_top + s(scale, 54.0) * 3 + s(scale, 4.0) + s(scale, 26.0) * 7 + s(scale, 8.0)
}

fn threshold_label_rect(scale: f32, body: &RECT, content_top: i32, index: u8) -> RECT {
    let row_top = thresholds_base(scale, content_top) + s(scale, 34.0) * index as i32;
    RECT {
        left: body.left,
        top: row_top,
        right: body.left + s(scale, 150.0),
        bottom: row_top + s(scale, 24.0),
    }
}

fn threshold_field_rect(scale: f32, body: &RECT, content_top: i32, index: u8) -> RECT {
    let row_top = thresholds_base(scale, content_top) + s(scale, 34.0) * index as i32;
    let _ = body;
    RECT {
        left: body.left + s(scale, 156.0),
        top: row_top,
        right: body.left + s(scale, 216.0),
        bottom: row_top + s(scale, 24.0),
    }
}

fn coffee_rect(scale: f32, body: &RECT, content_top: i32) -> RECT {
    let base = thresholds_base(scale, content_top) + s(scale, 34.0) * 2;
    RECT {
        left: body.left,
        top: base + s(scale, 12.0),
        right: body.right,
        bottom: base + s(scale, 12.0) + s(scale, 62.0),
    }
}

fn sponsor_rect(scale: f32, body: &RECT, content_top: i32) -> RECT {
    let coffee = coffee_rect(scale, body, content_top);
    RECT {
        left: body.left,
        top: coffee.bottom + s(scale, 10.0),
        right: body.right,
        bottom: coffee.bottom + s(scale, 10.0) + s(scale, 76.0),
    }
}

fn clip_to(rect: RECT, bounds: RECT) -> Option<RECT> {
    let clipped = RECT {
        left: rect.left.max(bounds.left),
        top: rect.top.max(bounds.top),
        right: rect.right.min(bounds.right),
        bottom: rect.bottom.min(bounds.bottom),
    };
    if clipped.right > clipped.left && clipped.bottom > clipped.top {
        Some(clipped)
    } else {
        None
    }
}

fn slider_values(index: u8, form: &SettingsForm) -> (f64, f64, f64, f64) {
    match index {
        1 => (form.window_opacity, 0.30, 1.0, 0.05),
        _ => (form.anti_dominance, 0.30, 0.85, 0.05),
    }
}

pub fn set_slider_from_x(app: &mut RamViewApp, index: u8, x: i32) {
    let (width, height) = settings_client_size(app);
    if width <= 0 || height <= 0 {
        return;
    }
    let geo = geometry(app.scale, width, height, app.settings_scroll);
    let track = slider_track(app.scale, &geo.body, geo.content_top, index);
    let span = (track.right - track.left).max(1) as f64;
    let fraction = (((x - track.left) as f64) / span).clamp(0.0, 1.0);

    let (_, minimum, maximum, step) = slider_values(index, &app.settings_form);
    let raw = minimum + fraction * (maximum - minimum);
    let snapped = (raw / step).round() * step;
    let value = snapped.clamp(minimum, maximum);

    match index {
        1 => app.settings_form.window_opacity = value,
        _ => app.settings_form.anti_dominance = value,
    }
}

pub fn toggle_check(app: &mut RamViewApp, index: u8) {
    let form = &mut app.settings_form;
    match index {
        0 => form.always_on_top = !form.always_on_top,
        1 => form.click_through = !form.click_through,
        2 => form.lock_position = !form.lock_position,
        3 => form.is_grouped = !form.is_grouped,
        4 => form.show_system = !form.show_system,
        5 => form.start_with_windows = !form.start_with_windows,
        _ => form.memory_alerts = !form.memory_alerts,
    }
}

fn settings_client_size(app: &RamViewApp) -> (i32, i32) {
    if app.settings_hwnd.is_invalid() {
        return (0, 0);
    }
    unsafe {
        let mut client = RECT::default();
        let _ =
            windows::Win32::UI::WindowsAndMessaging::GetClientRect(app.settings_hwnd, &mut client);
        (client.right, client.bottom)
    }
}

pub fn paint(app: &mut RamViewApp, surface: &Surface) {
    let scale = app.scale;
    let width = surface.width;
    let height = surface.height;
    let pad = s(scale, 20.0);
    let geo = geometry(scale, width, height, app.settings_scroll);
    let lang = app.settings_form.language;

    surface.begin_frame();
    surface.clear(CARD);
    surface.round_rect(
        RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
        s(scale, 12.0),
        None,
        Some(over(CARD, WHITE, 0x40)),
    );

    app.settings_hits.clear();

    // Header
    let title_font = app.fonts.get(16.0, true);
    surface.text(
        tr(lang, "Settings & Preferences", "设置与偏好"),
        RECT {
            left: pad,
            top: pad,
            right: width - pad - s(scale, 30.0),
            bottom: pad + s(scale, 26.0),
        },
        title_font,
        WHITE,
        TextOpts::left(false),
    );

    let close = RECT {
        left: width - pad - s(scale, 26.0),
        top: pad,
        right: width - pad,
        bottom: pad + s(scale, 26.0),
    };
    let close_hovered = app.settings_hover.as_ref() == Some(&HitId::SettingsClose);
    surface.round_rect(
        close,
        s(scale, 6.0),
        Some(if close_hovered {
            over(CARD, WHITE, 0x38)
        } else {
            over(CARD, WHITE, 0x1F)
        }),
        Some(over(CARD, WHITE, 0x30)),
    );
    let cross = s(scale, 4.0) as f32;
    let cx = (close.left as f32 + close.right as f32) * 0.5;
    let cy = (close.top as f32 + close.bottom as f32) * 0.5;
    let cross_width = (1.2 * scale).max(1.0);
    surface.line_f32(
        cx - cross,
        cy - cross,
        cx + cross,
        cy + cross,
        TEXT_PRIMARY,
        cross_width,
    );
    surface.line_f32(
        cx - cross,
        cy + cross,
        cx + cross,
        cy - cross,
        TEXT_PRIMARY,
        cross_width,
    );
    app.settings_hits.push(HitRegion {
        rect: close,
        id: HitId::SettingsClose,
    });

    // Body (scrolled)
    let saved = surface.save();
    surface.clip(geo.body);

    let label_font = app.fonts.get(12.0, true);
    let value_font = app.fonts.get(11.0, false);
    let slider_labels = [
        tr(lang, "Refresh Interval (seconds):", "刷新频率（秒）："),
        tr(lang, "Window Glass Opacity:", "窗口不透明度："),
        tr(
            lang,
            "Anti-Dominance Max Box Share (§6):",
            "防独占最大面积占比 (§6)：",
        ),
    ];

    for index in 0..3u8 {
        let label_rect = slider_label_rect(scale, &geo.body, geo.content_top, index);
        surface.text(
            slider_labels[index as usize],
            label_rect,
            label_font,
            LABEL,
            TextOpts::left(false),
        );

        // Row 0 is a typed numeric field: poll interval in whole seconds.
        if index == 0 {
            let field = interval_rect(scale, &geo.body, geo.content_top);
            let focused = app.settings_interval.focused;
            surface.round_rect(
                field,
                s(scale, 6.0),
                Some(over(CARD, WHITE, 0x18)),
                Some(if focused {
                    ACCENT
                } else {
                    over(CARD, WHITE, 0x35)
                }),
            );

            let field_font = app.fonts.get(12.0, false);
            let text_left = field.left + s(scale, 9.0);
            let interval_text = app.settings_interval.text.clone();
            let caret = app.settings_interval.caret.min(interval_text.len());
            surface.text(
                &interval_text,
                RECT {
                    left: text_left,
                    top: field.top,
                    right: field.right - s(scale, 8.0),
                    bottom: field.bottom,
                },
                field_font,
                WHITE,
                TextOpts::left(false),
            );

            if focused && app.caret_phase {
                let caret_x = text_left + surface.text_width(&interval_text[..caret], field_font);
                surface.fill(
                    RECT {
                        left: caret_x,
                        top: field.top + s(scale, 5.0),
                        right: caret_x + s(scale, 1.0).max(1),
                        bottom: field.bottom - s(scale, 5.0),
                    },
                    WHITE,
                );
            }

            surface.text(
                tr(lang, "seconds (0.1 - 600)", "秒（0.1 - 600）"),
                RECT {
                    left: field.right + s(scale, 8.0),
                    top: field.top,
                    right: geo.body.right,
                    bottom: field.bottom,
                },
                value_font,
                TEXT_MUTED,
                TextOpts::left(false),
            );

            if let Some(clamped) = clip_to(field, geo.body) {
                app.settings_hits.push(HitRegion {
                    rect: clamped,
                    id: HitId::SettingsInterval,
                });
            }
            continue;
        }

        let (value, minimum, maximum, _) = slider_values(index, &app.settings_form);
        let fraction = ((value - minimum) / (maximum - minimum)).clamp(0.0, 1.0) as f32;

        let track = slider_track(scale, &geo.body, geo.content_top, index);
        surface.round_rect(track, s(scale, 2.0), Some(over(CARD, WHITE, 0x25)), None);

        let filled_width = ((track.right - track.left) as f32 * fraction) as i32;
        if filled_width > 0 {
            surface.round_rect(
                RECT {
                    right: track.left + filled_width,
                    ..track
                },
                s(scale, 2.0),
                Some(ACCENT),
                None,
            );
        }

        let knob_radius = s(scale, 6.0);
        let knob_center = track.left + filled_width;
        let knob_center_y = (track.top + track.bottom) / 2;
        surface.ellipse(
            RECT {
                left: knob_center - knob_radius,
                top: knob_center_y - knob_radius,
                right: knob_center + knob_radius,
                bottom: knob_center_y + knob_radius,
            },
            ACCENT_LIGHT,
        );

        let display = format!("{:.0}%", value * 100.0);
        surface.text(
            &display,
            RECT {
                left: track.right + s(scale, 8.0),
                top: track.top - s(scale, 6.0),
                right: geo.body.right,
                bottom: track.bottom + s(scale, 10.0),
            },
            value_font,
            TEXT_MUTED,
            TextOpts::right(false),
        );

        let hit = RECT {
            left: track.left,
            top: track.top - s(scale, 8.0),
            right: track.right,
            bottom: track.bottom + s(scale, 8.0),
        };
        if let Some(clamped) = clip_to(hit, geo.body) {
            app.settings_hits.push(HitRegion {
                rect: clamped,
                id: HitId::SettingsSlider(index),
            });
        }
    }

    let check_labels = [
        tr(lang, "Always on Top (HUD Overlay)", "窗口置顶（HUD 悬浮）"),
        tr(
            lang,
            "Click-Through Mode (Pass clicks through overlay)",
            "点击穿透（鼠标点击穿透窗口）",
        ),
        tr(
            lang,
            "Lock Overlay Position (Prevent dragging)",
            "锁定窗口位置（禁止拖动）",
        ),
        tr(
            lang,
            "Group Same-Name Process Instances",
            "合并同名进程实例",
        ),
        tr(
            lang,
            "Show Windows System Processes",
            "显示 Windows 系统进程",
        ),
        tr(lang, "Start Automatically with Windows", "开机自动启动"),
        tr(
            lang,
            "Memory Usage Alerts (tray balloon)",
            "内存占用告警（托盘气泡）",
        ),
    ];
    let check_values = [
        app.settings_form.always_on_top,
        app.settings_form.click_through,
        app.settings_form.lock_position,
        app.settings_form.is_grouped,
        app.settings_form.show_system,
        app.settings_form.start_with_windows,
        app.settings_form.memory_alerts,
    ];

    for index in 0..7u8 {
        let row = checkbox_rect(scale, &geo.body, geo.content_top, index);
        let box_size = s(scale, 14.0);
        let checker = RECT {
            left: row.left,
            top: (row.top + row.bottom) / 2 - box_size / 2,
            right: row.left + box_size,
            bottom: (row.top + row.bottom) / 2 + box_size / 2,
        };
        let checked = check_values[index as usize];

        surface.round_rect(
            checker,
            s(scale, 3.0),
            Some(if checked {
                ACCENT
            } else {
                over(CARD, WHITE, 0x18)
            }),
            Some(if checked {
                ACCENT_LIGHT
            } else {
                over(CARD, WHITE, 0x30)
            }),
        );

        if checked {
            surface.line(
                checker.left + s(scale, 3.0),
                checker.top + s(scale, 7.0),
                checker.left + s(scale, 6.0),
                checker.top + s(scale, 10.0),
                WHITE,
                s(scale, 1.0).max(1),
            );
            surface.line(
                checker.left + s(scale, 6.0),
                checker.top + s(scale, 10.0),
                checker.left + s(scale, 11.0),
                checker.top + s(scale, 4.0),
                WHITE,
                s(scale, 1.0).max(1),
            );
        }

        surface.text(
            check_labels[index as usize],
            RECT {
                left: checker.right + s(scale, 8.0),
                top: row.top,
                right: row.right,
                bottom: row.bottom,
            },
            app.fonts.get(12.0, false),
            LABEL,
            TextOpts::left(false),
        );

        if let Some(clamped) = clip_to(checker, geo.body) {
            app.settings_hits.push(HitRegion {
                rect: clamped,
                id: HitId::SettingsCheck(index),
            });
        }
    }

    // Memory alert thresholds: typed numeric fields (percent).
    let threshold_labels = [
        tr(lang, "High Memory Threshold (%):", "偏高内存告警阈值 (%)："),
        tr(
            lang,
            "Critical Memory Threshold (%):",
            "严重内存告警阈值 (%)：",
        ),
    ];
    for index in 0..2u8 {
        let label_rect = threshold_label_rect(scale, &geo.body, geo.content_top, index);
        surface.text(
            threshold_labels[index as usize],
            label_rect,
            app.fonts.get(12.0, false),
            LABEL,
            TextOpts::left(false),
        );

        let field = threshold_field_rect(scale, &geo.body, geo.content_top, index);
        let state = if index == 0 {
            &app.settings_high
        } else {
            &app.settings_critical
        };
        let focused = state.focused;
        let value_text = state.text.clone();
        let caret = state.caret.min(value_text.len());
        surface.round_rect(
            field,
            s(scale, 6.0),
            Some(over(CARD, WHITE, 0x18)),
            Some(if focused {
                ACCENT
            } else {
                over(CARD, WHITE, 0x35)
            }),
        );
        let field_font = app.fonts.get(12.0, false);
        let text_left = field.left + s(scale, 8.0);
        surface.text(
            &value_text,
            RECT {
                left: text_left,
                top: field.top,
                right: field.right - s(scale, 4.0),
                bottom: field.bottom,
            },
            field_font,
            WHITE,
            TextOpts::left(false),
        );
        if focused && app.caret_phase {
            let caret_x = text_left + surface.text_width(&value_text[..caret], field_font);
            surface.fill(
                RECT {
                    left: caret_x,
                    top: field.top + s(scale, 4.0),
                    right: caret_x + s(scale, 1.0).max(1),
                    bottom: field.bottom - s(scale, 4.0),
                },
                WHITE,
            );
        }
        surface.text(
            "%",
            RECT {
                left: field.right + s(scale, 4.0),
                top: field.top,
                right: geo.body.right,
                bottom: field.bottom,
            },
            value_font,
            TEXT_MUTED,
            TextOpts::left(false),
        );

        if let Some(clamped) = clip_to(field, geo.body) {
            app.settings_hits.push(HitRegion {
                rect: clamped,
                id: if index == 0 {
                    HitId::SettingsHighThreshold
                } else {
                    HitId::SettingsCriticalThreshold
                },
            });
        }
    }

    // Support developer card
    let coffee = coffee_rect(scale, &geo.body, geo.content_top);
    surface.round_rect(
        coffee,
        s(scale, 8.0),
        Some(over(CARD, WHITE, 0x1A)),
        Some(over(CARD, WHITE, 0x35)),
    );
    surface.text(
        tr(lang, "Enjoying RAM View?", "喜欢 RAM View 吗？"),
        RECT {
            left: coffee.left + s(scale, 12.0),
            top: coffee.top + s(scale, 6.0),
            right: coffee.right - s(scale, 12.0),
            bottom: coffee.top + s(scale, 28.0),
        },
        app.fonts.get(12.0, true),
        WHITE,
        TextOpts::left(false),
    );
    surface.text(
        tr(
            lang,
            "Support development with a coffee",
            "请我喝杯咖啡，支持后续开发",
        ),
        RECT {
            left: coffee.left + s(scale, 12.0),
            top: coffee.top + s(scale, 28.0),
            right: coffee.right - s(scale, 12.0),
            bottom: coffee.top + s(scale, 52.0),
        },
        app.fonts.get(11.0, false),
        TEXT_MUTED,
        TextOpts::left(false),
    );

    let coffee_label = tr(lang, "Buy Me a Coffee", "请喝咖啡");
    let coffee_font = app.fonts.get(12.0, false);
    let button_width = surface.text_width(coffee_label, coffee_font) + s(scale, 20.0);
    let coffee_button = RECT {
        left: coffee.right - s(scale, 12.0) - button_width,
        top: (coffee.top + coffee.bottom) / 2 - s(scale, 13.0),
        right: coffee.right - s(scale, 12.0),
        bottom: (coffee.top + coffee.bottom) / 2 + s(scale, 13.0),
    };
    let coffee_hovered = app.settings_hover.as_ref() == Some(&HitId::SettingsCoffee);
    surface.round_rect(
        coffee_button,
        s(scale, 6.0),
        Some(over(AMBER, WHITE, if coffee_hovered { 51 } else { 0 })),
        Some(AMBER_BORDER),
    );
    surface.text(
        coffee_label,
        coffee_button,
        coffee_font,
        WHITE,
        TextOpts::centered(false),
    );

    if let Some(clamped) = clip_to(coffee_button, geo.body) {
        app.settings_hits.push(HitRegion {
            rect: clamped,
            id: HitId::SettingsCoffee,
        });
    }

    // Sponsor card for the Rust secondary-development author.
    let sponsor = sponsor_rect(scale, &geo.body, geo.content_top);
    surface.round_rect(
        sponsor,
        s(scale, 8.0),
        Some(over(CARD, WHITE, 0x1A)),
        Some(over(CARD, WHITE, 0x35)),
    );
    let sponsor_label = tr(lang, "Sponsor QR", "查看赞赏码");
    let sponsor_button_font = app.fonts.get(12.0, false);
    let sponsor_button_width =
        surface.text_width(sponsor_label, sponsor_button_font) + s(scale, 20.0);
    let sponsor_button = RECT {
        left: sponsor.right - s(scale, 12.0) - sponsor_button_width,
        top: (sponsor.top + sponsor.bottom) / 2 - s(scale, 13.0),
        right: sponsor.right - s(scale, 12.0),
        bottom: (sponsor.top + sponsor.bottom) / 2 + s(scale, 13.0),
    };
    let sponsor_text_right = sponsor_button.left - s(scale, 10.0);

    surface.text(
        tr(
            lang,
            "RAM VIEW-Rust author: s13mjl",
            "RAM VIEW-Rust 二次开发作者：s13mjl",
        ),
        RECT {
            left: sponsor.left + s(scale, 12.0),
            top: sponsor.top + s(scale, 10.0),
            right: sponsor_text_right,
            bottom: sponsor.top + s(scale, 32.0),
        },
        app.fonts.get(12.0, true),
        WHITE,
        TextOpts::left(false),
    );
    surface.text(
        tr(
            lang,
            "Rust rewrite forked from the original RAMView",
            "基于原版 RAMView 二次开发的 Rust 版本",
        ),
        RECT {
            left: sponsor.left + s(scale, 12.0),
            top: sponsor.top + s(scale, 34.0),
            right: sponsor_text_right,
            bottom: sponsor.top + s(scale, 58.0),
        },
        app.fonts.get(11.0, false),
        TEXT_MUTED,
        TextOpts::left(false),
    );

    let sponsor_hovered = app.settings_hover.as_ref() == Some(&HitId::SettingsSponsor);
    surface.round_rect(
        sponsor_button,
        s(scale, 6.0),
        Some(over(ACCENT, WHITE, if sponsor_hovered { 46 } else { 0 })),
        Some(ACCENT_LIGHT),
    );
    surface.text(
        sponsor_label,
        sponsor_button,
        sponsor_button_font,
        WHITE,
        TextOpts::centered(false),
    );
    if let Some(clamped) = clip_to(sponsor_button, geo.body) {
        app.settings_hits.push(HitRegion {
            rect: clamped,
            id: HitId::SettingsSponsor,
        });
    }

    surface.restore(saved);

    // Footer
    let footer_font = app.fonts.get(12.0, false);
    let cancel = RECT {
        left: geo.footer.right - s(scale, 110.0) - s(scale, 10.0) - s(scale, 80.0),
        top: geo.footer.top,
        right: geo.footer.right - s(scale, 110.0) - s(scale, 10.0),
        bottom: geo.footer.bottom,
    };
    let save = RECT {
        left: geo.footer.right - s(scale, 110.0),
        top: geo.footer.top,
        right: geo.footer.right,
        bottom: geo.footer.bottom,
    };

    let cancel_hovered = app.settings_hover.as_ref() == Some(&HitId::SettingsCancel);
    surface.round_rect(
        cancel,
        s(scale, 6.0),
        Some(over(CARD, WHITE, if cancel_hovered { 0x38 } else { 0x1F })),
        Some(over(CARD, WHITE, 0x30)),
    );
    surface.text(
        tr(lang, "Cancel", "取消"),
        cancel,
        footer_font,
        TEXT_PRIMARY,
        TextOpts::centered(false),
    );

    let save_hovered = app.settings_hover.as_ref() == Some(&HitId::SettingsSave);
    surface.round_rect(
        save,
        s(scale, 6.0),
        Some(over(ACCENT, WHITE, if save_hovered { 46 } else { 0 })),
        Some(ACCENT_LIGHT),
    );
    surface.text(
        tr(lang, "Save Settings", "保存设置"),
        save,
        footer_font,
        WHITE,
        TextOpts::centered(false),
    );

    // Language switch: applied immediately, persisted with Save.
    let language_font = app.fonts.get(11.0, false);
    let mut language_left = geo.footer.left;
    let language_options = [(Language::Chinese, "中文"), (Language::English, "English")];
    for (index, (language, label)) in language_options.into_iter().enumerate() {
        let chip_width = surface.text_width(label, language_font) + s(scale, 18.0);
        let chip = RECT {
            left: language_left,
            top: geo.footer.top + s(scale, 2.0),
            right: language_left + chip_width,
            bottom: geo.footer.bottom - s(scale, 2.0),
        };
        let selected = app.settings_form.language == language;
        let hovered = app.settings_hover.as_ref() == Some(&HitId::SettingsLanguage(index as u8));
        surface.round_rect(
            chip,
            s(scale, 5.0),
            Some(if selected {
                ACCENT
            } else {
                over(CARD, WHITE, if hovered { 0x38 } else { 0x1F })
            }),
            Some(if selected {
                ACCENT_LIGHT
            } else {
                over(CARD, WHITE, 0x30)
            }),
        );
        surface.text(
            label,
            chip,
            language_font,
            if selected { WHITE } else { TEXT_PRIMARY },
            TextOpts::centered(false),
        );
        app.settings_hits.push(HitRegion {
            rect: chip,
            id: HitId::SettingsLanguage(index as u8),
        });
        language_left += chip_width + s(scale, 6.0);
    }

    app.settings_hits.push(HitRegion {
        rect: cancel,
        id: HitId::SettingsCancel,
    });
    app.settings_hits.push(HitRegion {
        rect: save,
        id: HitId::SettingsSave,
    });

    // Keep HUD referenced as the compositing base for the shared palette.
    let _ = HUD;

    let sponsor = sponsor_rect(scale, &geo.body, geo.content_top);
    app.settings_max_scroll =
        (sponsor.bottom + app.settings_scroll + s(scale, 4.0) - geo.body.bottom).max(0);
    if app.settings_scroll > app.settings_max_scroll {
        app.settings_scroll = app.settings_max_scroll;
    }

    if app.sponsor_popup {
        paint_sponsor_popup(app, surface, width, height, lang);
    }
}

fn paint_sponsor_popup(
    app: &mut RamViewApp,
    surface: &Surface,
    width: i32,
    height: i32,
    lang: Language,
) {
    let scale = app.scale;
    let s = |dip: f32| s(scale, dip);
    let full = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    };
    surface.fill_alpha(full, Rgb::new(0, 0, 0), 0x99);
    app.settings_hits.push(HitRegion {
        rect: full,
        id: HitId::SettingsSponsorBackdrop,
    });

    let card_width = s(320.0).min(width - s(24.0));
    let card_height = s(380.0).min(height - s(24.0));
    let card = RECT {
        left: (width - card_width) / 2,
        top: (height - card_height) / 2,
        right: (width + card_width) / 2,
        bottom: (height + card_height) / 2,
    };
    let card_bg = Rgb::new(0x0B, 0x0F, 0x19);
    surface.round_rect(
        card,
        s(12.0),
        Some(card_bg),
        Some(over(card_bg, WHITE, 0x50)),
    );
    app.settings_hits.push(HitRegion {
        rect: card,
        id: HitId::SettingsSponsorCard,
    });

    surface.text(
        tr(lang, "Sponsor RAM VIEW-Rust", "赞赏支持 RAM VIEW-Rust"),
        RECT {
            left: card.left + s(16.0),
            top: card.top + s(16.0),
            right: card.right - s(16.0),
            bottom: card.top + s(40.0),
        },
        app.fonts.get(15.0, true),
        WHITE,
        TextOpts::centered(false),
    );
    surface.text(
        tr(
            lang,
            "Scan to support s13mjl, Rust version author",
            "扫码赞赏，支持 Rust 二次开发作者 s13mjl",
        ),
        RECT {
            left: card.left + s(16.0),
            top: card.top + s(42.0),
            right: card.right - s(16.0),
            bottom: card.top + s(60.0),
        },
        app.fonts.get(11.0, false),
        TEXT_MUTED,
        TextOpts::centered(false),
    );

    let plate_size = s(216.0)
        .min(card_width - s(32.0))
        .min(card_height - s(164.0));
    let plate = RECT {
        left: (card.left + card.right - plate_size) / 2,
        top: card.top + s(72.0),
        right: (card.left + card.right + plate_size) / 2,
        bottom: card.top + s(72.0) + plate_size,
    };
    surface.round_rect(
        plate,
        s(10.0),
        Some(Rgb::new(0xFF, 0xFF, 0xFF)),
        Some(over(WHITE, Rgb::new(0, 0, 0), 0x30)),
    );
    let qr_rect = RECT {
        left: plate.left + s(8.0),
        top: plate.top + s(8.0),
        right: plate.right - s(8.0),
        bottom: plate.bottom - s(8.0),
    };
    app.icons
        .draw(surface, "sponsor_qr", Some(SPONSOR_QR_PNG), qr_rect, 255);

    surface.text(
        tr(
            lang,
            "Author: s13mjl · Rust secondary development",
            "作者：s13mjl · Rust 二次开发版本",
        ),
        RECT {
            left: card.left + s(16.0),
            top: plate.bottom + s(8.0),
            right: card.right - s(16.0),
            bottom: plate.bottom + s(26.0),
        },
        app.fonts.get(11.0, false),
        TEXT_MUTED,
        TextOpts::centered(false),
    );

    let close_label = tr(lang, "Close", "关闭");
    let close_font = app.fonts.get(12.0, false);
    let close_width = s(100.0).min(card_width - s(32.0));
    let close = RECT {
        left: (card.left + card.right - close_width) / 2,
        top: card.bottom - s(16.0) - s(28.0),
        right: (card.left + card.right + close_width) / 2,
        bottom: card.bottom - s(16.0),
    };
    let close_hovered = app.settings_hover.as_ref() == Some(&HitId::SettingsSponsorClose);
    surface.round_rect(
        close,
        s(6.0),
        Some(over(ACCENT, WHITE, if close_hovered { 46 } else { 0 })),
        Some(ACCENT_LIGHT),
    );
    surface.text(
        close_label,
        close,
        close_font,
        WHITE,
        TextOpts::centered(false),
    );
    app.settings_hits.push(HitRegion {
        rect: close,
        id: HitId::SettingsSponsorClose,
    });
}
