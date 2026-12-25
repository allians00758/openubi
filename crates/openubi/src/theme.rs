// SPDX-License-Identifier: GPL-3.0-or-later
//! Colours and widget styles. A look of its own: ink with one green accent.

use iced::widget::{button, container, pick_list, progress_bar, scrollable, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector, border};

/// Noto Sans, SIL Open Font License 1.1 (assets/OFL.txt).
pub const REGULAR: &[u8] = include_bytes!("../assets/NotoSans-Regular.ttf");
pub const BOLD: &[u8] = include_bytes!("../assets/NotoSans-Bold.ttf");
pub const FONT: iced::Font = iced::Font::with_name("Noto Sans");

const fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const PAGE: Color = rgb(0x0f1217);
pub const SIDE: Color = rgb(0x0b0d11);
pub const PANEL: Color = rgb(0x181c23);
pub const RAISED: Color = rgb(0x222832);
pub const HOVER: Color = rgb(0x2c3440);
pub const LINE: Color = rgb(0x29303b);
pub const TEXT: Color = rgb(0xeef1f5);
pub const SOFT: Color = rgb(0xb3bbc7);
pub const MUTED: Color = rgb(0x8a94a3);
pub const ACCENT: Color = rgb(0x3ddc97);
const ACCENT_HOVER: Color = rgb(0x63e8b0);
const ON_ACCENT: Color = rgb(0x06281a);
pub const WARN: Color = rgb(0xf2b84b);
pub const BAD: Color = rgb(0xff7b7b);

pub fn theme() -> Theme {
    Theme::custom(
        "OpenUbi",
        iced::theme::Palette { background: PAGE, text: TEXT, primary: ACCENT, success: ACCENT, warning: WARN, danger: BAD },
    )
}

fn button_style(background: Option<Color>, text: Color, radius: f32) -> button::Style {
    button::Style {
        background: background.map(Background::Color),
        text_color: text,
        border: border::rounded(radius),
        ..Default::default()
    }
}

fn faded(style: button::Style) -> button::Style {
    button::Style {
        background: style.background.map(|background| background.scale_alpha(0.45)),
        text_color: style.text_color.scale_alpha(0.5),
        ..style
    }
}

/// The one thing to do on a page.
pub fn primary(_: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => button_style(Some(ACCENT), ON_ACCENT, 8.0),
        button::Status::Hovered | button::Status::Pressed => button_style(Some(ACCENT_HOVER), ON_ACCENT, 8.0),
        button::Status::Disabled => faded(button_style(Some(RAISED), TEXT, 8.0)),
    }
}

pub fn plain(_: &Theme, status: button::Status) -> button::Style {
    match status {
        button::Status::Active => button_style(Some(RAISED), TEXT, 8.0),
        button::Status::Hovered | button::Status::Pressed => button_style(Some(HOVER), TEXT, 8.0),
        button::Status::Disabled => faded(button_style(Some(RAISED), TEXT, 8.0)),
    }
}

pub fn danger(_: &Theme, status: button::Status) -> button::Style {
    let shade = if matches!(status, button::Status::Active) { rgb(0x3a2226) } else { rgb(0x542c31) };
    button_style(Some(shade), BAD, 8.0)
}

pub fn link(_: &Theme, status: button::Status) -> button::Style {
    button_style(None, if matches!(status, button::Status::Active) { SOFT } else { TEXT }, 6.0)
}

/// An entry of the side bar, or a tab.
pub fn tab(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| match (selected, status) {
        (true, _) => button_style(Some(RAISED), TEXT, 8.0),
        (false, button::Status::Active) => button_style(None, SOFT, 8.0),
        (false, _) => button_style(Some(PANEL), TEXT, 8.0),
    }
}

pub fn card(_: &Theme, status: button::Status) -> button::Style {
    let hovered = !matches!(status, button::Status::Active);
    button::Style {
        background: Some(Background::Color(if hovered { RAISED } else { PANEL })),
        text_color: TEXT,
        border: Border { color: if hovered { ACCENT } else { Color::TRANSPARENT }, width: 1.5, radius: 10.0.into() },
        shadow: Shadow { color: Color::BLACK.scale_alpha(0.3), offset: Vector::new(0.0, 2.0), blur_radius: 8.0 },
        ..Default::default()
    }
}

pub fn filled(color: Color, radius: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(color)),
        border: border::rounded(radius),
        ..Default::default()
    }
}

/// Lets writing over a picture be read.
pub fn scrim(_: &Theme) -> container::Style {
    let gradient = iced::gradient::Linear::new(iced::Degrees(180.0))
        .add_stop(0.0, PAGE.scale_alpha(0.15))
        .add_stop(0.45, PAGE.scale_alpha(0.55))
        .add_stop(1.0, PAGE);
    container::Style { background: Some(Background::Gradient(gradient.into())), ..Default::default() }
}

pub fn input(_: &Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: Background::Color(PANEL),
        border: Border { color: if focused { ACCENT } else { LINE }, width: 1.0, radius: 8.0.into() },
        icon: MUTED,
        placeholder: MUTED,
        value: TEXT,
        selection: ACCENT.scale_alpha(0.35),
    }
}

pub fn pick(_: &Theme, status: pick_list::Status) -> pick_list::Style {
    let active = matches!(status, pick_list::Status::Active);
    pick_list::Style {
        text_color: TEXT,
        placeholder_color: MUTED,
        handle_color: SOFT,
        background: Background::Color(if active { RAISED } else { HOVER }),
        border: border::rounded(8.0),
    }
}

pub fn bar(paused: bool) -> impl Fn(&Theme) -> progress_bar::Style {
    move |_| progress_bar::Style {
        background: Background::Color(LINE),
        bar: Background::Color(if paused { MUTED } else { ACCENT }),
        border: border::rounded(4.0),
    }
}

pub fn scroll(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut style = scrollable::default(theme, status);
    style.vertical_rail.background = None;
    style.vertical_rail.scroller.background = Background::Color(HOVER);
    style
}

/// A colour for a game without a picture.
pub fn game_color(id: u32) -> Color {
    let colors = [0x2d5f73, 0x5b4a82, 0x7a4a5c, 0x3f6b4f, 0x7a5c38, 0x3c5290, 0x6b3f6b, 0x4a6a74];
    rgb(colors[(id.wrapping_mul(2_654_435_761) >> 16) as usize % colors.len()])
}

/// The program's icon: an open ring around a play sign.
pub fn icon_pixels(size: u32) -> Vec<u8> {
    let half = size as f32 / 2.0;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (mut ring, mut back) = (0.0, 0.0);
            for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                let (u, v) = ((x as f32 + sx - half) / half, (y as f32 + sy - half) / half);
                let (qx, qy) = ((u.abs() - 0.68).max(0.0), (v.abs() - 0.68).max(0.0));
                if (qx * qx + qy * qy).sqrt() < 0.3 {
                    back += 0.25;
                }
                let radius = (u * u + v * v).sqrt();
                let gap = u > 0.0 && v.abs() < 0.2;
                let play = u > -0.2 && u < 0.32 && v.abs() < (0.32 - u) * 0.6;
                if ((0.5..0.66).contains(&radius) && !gap) || play {
                    ring += 0.25;
                }
            }
            let mix = |a: f32, b: f32| ((a + (b - a) * ring) * 255.0) as u8;
            out.extend([mix(PANEL.r, ACCENT.r), mix(PANEL.g, ACCENT.g), mix(PANEL.b, ACCENT.b), (back * 255.0) as u8]);
        }
    }
    out
}
