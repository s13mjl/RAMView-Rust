use ramview_core::i18n::{tr, Language};
use windows::Win32::Foundation::RECT;

use crate::app::RamViewApp;
use crate::hit::{HitId, HitRegion};
use crate::render::{
    over, Font, Rgb, Surface, TextOpts, ACCENT, ACCENT_LIGHT, TEXT_MUTED, TEXT_PRIMARY, WHITE,
};
use crate::ui::settings_window::SPONSOR_QR_PNG;

const CARD: Rgb = Rgb::new(0x0F, 0x17, 0x2A);

fn s(scale: f32, dip: f32) -> i32 {
    (dip * scale).round() as i32
}

pub fn paint(app: &mut RamViewApp, surface: &Surface) {
    let scale = app.scale;
    let width = surface.width;
    let height = surface.height;
    let pad = s(scale, 20.0);
    let lang = app.vm.language;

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

    app.support_hits.clear();

    // Header
    surface.text(
        tr(lang, "Support Developer", "支持开发者"),
        RECT {
            left: pad,
            top: pad,
            right: width - pad - s(scale, 30.0),
            bottom: pad + s(scale, 26.0),
        },
        app.fonts.get(16.0, true),
        WHITE,
        TextOpts::left(false),
    );

    let close = RECT {
        left: width - pad - s(scale, 26.0),
        top: pad,
        right: width - pad,
        bottom: pad + s(scale, 26.0),
    };
    let close_hovered = app.support_hover.as_ref() == Some(&HitId::SupportClose);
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
    app.support_hits.push(HitRegion {
        rect: close,
        id: HitId::SupportClose,
    });

    if app.support_show_qr {
        paint_qr(app, surface, lang, pad, width, height);
    } else {
        paint_choices(app, surface, lang, pad, width);
    }
}

fn paint_choices(
    app: &mut RamViewApp,
    surface: &Surface,
    lang: Language,
    pad: i32,
    width: i32,
) {
    let scale = app.scale;
    let s = |dip: f32| s(scale, dip);

    surface.text(
        tr(
            lang,
            "Choose who you would like to support",
            "请选择你要支持的开发者",
        ),
        RECT {
            left: pad,
            top: pad + s(36.0),
            right: width - pad,
            bottom: pad + s(56.0),
        },
        app.fonts.get(11.0, false),
        TEXT_MUTED,
        TextOpts::left(false),
    );

    let card_height = s(92.0);
    let gap = s(12.0);
    let first_top = pad + s(64.0);
    let options = [
        (
            HitId::SupportOriginal,
            tr(
                lang,
                "Original author · Ahmadhassan806",
                "原作者 · Ahmadhassan806",
            ),
            tr(
                lang,
                "Creator of the original RAMView",
                "原版 RAMView 作者",
            ),
            tr(lang, "Visit website", "前往网站"),
            false,
        ),
        (
            HitId::SupportAuthor,
            tr(
                lang,
                "Rust version author · s13mjl",
                "Rust 二次开发作者 · s13mjl",
            ),
            tr(
                lang,
                "Rust rewrite forked from RAMView",
                "基于原版 RAMView 二次开发的 Rust 版本",
            ),
            tr(lang, "View QR Code", "查看赞赏码"),
            true,
        ),
    ];

    for (index, (id, title, description, action, primary)) in
        options.into_iter().enumerate()
    {
        let top = first_top + (card_height + gap) * index as i32;
        let card = RECT {
            left: pad,
            top,
            right: width - pad,
            bottom: top + card_height,
        };
        let hovered = app.support_hover.as_ref() == Some(&id);
        surface.round_rect(
            card,
            s(8.0),
            Some(over(CARD, WHITE, if hovered { 0x26 } else { 0x1A })),
            Some(over(CARD, WHITE, if hovered { 0x60 } else { 0x35 })),
        );

        let action_font = app.fonts.get(12.0, false);
        let action_width = surface.text_width(action, action_font) + s(20.0);
        let button = RECT {
            left: card.right - s(12.0) - action_width,
            top: (card.top + card.bottom) / 2 - s(13.0),
            right: card.right - s(12.0),
            bottom: (card.top + card.bottom) / 2 + s(13.0),
        };
        let text_right = button.left - s(10.0);

        surface.text(
            title,
            RECT {
                left: card.left + s(12.0),
                top: card.top + s(14.0),
                right: text_right,
                bottom: card.top + s(36.0),
            },
            app.fonts.get(12.0, true),
            WHITE,
            TextOpts::left(true),
        );
        surface.text(
            description,
            RECT {
                left: card.left + s(12.0),
                top: card.top + s(40.0),
                right: text_right,
                bottom: card.top + s(62.0),
            },
            app.fonts.get(11.0, false),
            TEXT_MUTED,
            TextOpts::left(true),
        );

        paint_action_button(
            surface,
            button,
            action,
            action_font,
            hovered,
            primary,
            scale,
        );

        app.support_hits.push(HitRegion {
            rect: card,
            id: id.clone(),
        });
        app.support_hits.push(HitRegion { rect: button, id });
    }

    let hint_top = first_top + (card_height + gap) * 2 + s(8.0);
    surface.text(
        tr(
            lang,
            "Thank you for supporting the developers!",
            "感谢你支持开发者！",
        ),
        RECT {
            left: pad,
            top: hint_top,
            right: width - pad,
            bottom: hint_top + s(20.0),
        },
        app.fonts.get(11.0, false),
        TEXT_MUTED,
        TextOpts::centered(false),
    );
}

fn paint_action_button(
    surface: &Surface,
    rect: RECT,
    label: &str,
    font: Font,
    hovered: bool,
    primary: bool,
    scale: f32,
) {
    if primary {
        surface.round_rect(
            rect,
            s(scale, 6.0),
            Some(over(ACCENT, WHITE, if hovered { 46 } else { 0 })),
            Some(ACCENT_LIGHT),
        );
    } else {
        surface.round_rect(
            rect,
            s(scale, 6.0),
            Some(over(CARD, WHITE, if hovered { 0x38 } else { 0x1F })),
            Some(over(CARD, WHITE, 0x35)),
        );
    }
    surface.text(
        label,
        rect,
        font,
        if primary { WHITE } else { TEXT_PRIMARY },
        TextOpts::centered(false),
    );
}

fn paint_qr(
    app: &mut RamViewApp,
    surface: &Surface,
    lang: Language,
    pad: i32,
    width: i32,
    height: i32,
) {
    let scale = app.scale;
    let s = |dip: f32| s(scale, dip);

    surface.text(
        tr(
            lang,
            "Scan to support s13mjl, author of RAM VIEW-Rust",
            "扫码赞赏，支持 RAM VIEW-Rust 二次开发作者 s13mjl",
        ),
        RECT {
            left: pad,
            top: pad + s(36.0),
            right: width - pad,
            bottom: pad + s(56.0),
        },
        app.fonts.get(11.0, false),
        TEXT_MUTED,
        TextOpts::centered(true),
    );

    let plate_size = s(216.0).min(width - pad * 2).min(height - s(172.0));
    let plate = RECT {
        left: (width - plate_size) / 2,
        top: pad + s(64.0),
        right: (width + plate_size) / 2,
        bottom: pad + s(64.0) + plate_size,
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
    app.icons.draw(
        surface,
        "sponsor_qr",
        Some(SPONSOR_QR_PNG),
        qr_rect,
        255,
    );

    surface.text(
        tr(
            lang,
            "Author: s13mjl · RAM VIEW-Rust secondary developer",
            "作者：s13mjl · RAM VIEW-Rust 二次开发作者",
        ),
        RECT {
            left: pad,
            top: plate.bottom + s(6.0),
            right: width - pad,
            bottom: plate.bottom + s(24.0),
        },
        app.fonts.get(11.0, false),
        TEXT_MUTED,
        TextOpts::centered(true),
    );

    let back_label = tr(lang, "Back", "返回");
    let back_font = app.fonts.get(12.0, false);
    let back_width = s(110.0).min(width - pad * 2);
    let back = RECT {
        left: (width - back_width) / 2,
        top: height - pad - s(28.0),
        right: (width + back_width) / 2,
        bottom: height - pad,
    };
    let back_hovered = app.support_hover.as_ref() == Some(&HitId::SupportBack);
    surface.round_rect(
        back,
        s(6.0),
        Some(over(CARD, WHITE, if back_hovered { 0x38 } else { 0x1F })),
        Some(over(CARD, WHITE, 0x35)),
    );
    surface.text(
        back_label,
        back,
        back_font,
        TEXT_PRIMARY,
        TextOpts::centered(false),
    );
    app.support_hits.push(HitRegion {
        rect: back,
        id: HitId::SupportBack,
    });
}
