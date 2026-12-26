//! OChart-original vector source badges for the keyless venues.
//!
//! No exchange logos or third-party artwork are bundled: each venue gets a simple rounded
//! monogram badge in OChart's own colour, drawn with the logical painter so it scales with DPI
//! and text scale.

use ochart_render::{Color, TextAlign};
use ochart_ui::TypeToken;
use ochart_ui::painter::Painter;

/// Badge fill colour for a venue (OChart palette; unknown venues use a neutral slate).
pub(crate) fn venue_badge_color(venue: &str) -> Color {
    match venue.trim().to_ascii_uppercase().as_str() {
        "BINANCE" => Color::rgba(0xF0, 0xB9, 0x0B, 255),
        "BYBIT" => Color::rgba(0xEA, 0x58, 0x0C, 255),
        "OKX" => Color::rgba(0x25, 0x63, 0xEB, 255),
        "COINBASE" => Color::rgba(0x02, 0x84, 0xC7, 255),
        "KRAKEN" => Color::rgba(0x7C, 0x3A, 0xED, 255),
        "HYPERLIQUID" => Color::rgba(0x05, 0x96, 0x69, 255),
        "DERIBIT" => Color::rgba(0xBE, 0x18, 0x5D, 255),
        _ => Color::rgba(0x47, 0x55, 0x69, 255),
    }
}

/// Two-letter OChart monogram drawn inside the badge.
pub(crate) fn venue_monogram(venue: &str) -> String {
    match venue.trim().to_ascii_uppercase().as_str() {
        "BINANCE" => String::from("BI"),
        "BYBIT" => String::from("BY"),
        "OKX" => String::from("OK"),
        "COINBASE" => String::from("CB"),
        "KRAKEN" => String::from("KR"),
        "HYPERLIQUID" => String::from("HL"),
        "DERIBIT" => String::from("DB"),
        other => {
            let monogram: String = other
                .chars()
                .filter(|character| character.is_ascii_alphanumeric())
                .take(2)
                .collect();
            if monogram.is_empty() {
                String::from("OC")
            } else {
                monogram
            }
        }
    }
}

/// Text colour with readable contrast on a badge fill (near-black on bright amber, white
/// on the darker colours).
fn badge_text_color(fill: Color) -> Color {
    if ochart_ui::theme::relative_luminance(fill) > 0.42 {
        Color::rgba(15, 23, 42, 255)
    } else {
        Color::rgba(255, 255, 255, 255)
    }
}

/// Paints a `size` x `size` DIP source badge for `venue` into the top-left of `painter`.
pub(crate) fn paint_venue_badge(painter: &mut Painter<'_>, venue: &str, size: f32) {
    let size = size.max(12.0);
    let fill = venue_badge_color(venue);
    let inset = 0.5_f32;
    let side = size - 2.0 * inset;
    let radius = side * 0.32;
    painter.rounded_rect(inset, inset, side, side, radius, Some(fill), None);
    painter.rounded_rect(
        inset,
        inset,
        side,
        side,
        radius,
        None,
        Some((1.0, Color::rgba(255, 255, 255, 30))),
    );
    let monogram = venue_monogram(venue);
    let text_y = (size - 13.0) * 0.5 - 0.5;
    painter.text_with(
        0.0,
        text_y,
        Some(size),
        &monogram,
        TypeToken::Caption,
        badge_text_color(fill),
        TextAlign::Center,
        false,
        false,
    );
}
