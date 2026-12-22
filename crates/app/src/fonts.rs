//! The system's own fonts, as Wayplorer uses them.

use waykit::{Font, FontFallbacks, font};

/// SF Pro Text, Apple's font for text up to 19 points.
pub const TEXT: &str = "SF Pro Text";
/// For text of 20 points and up.
pub const DISPLAY: &str = "SF Pro Display";
/// For Arabic, which SF Pro doesn't have.
const ARABIC: &str = "Noto Sans Arabic";

pub fn ui() -> Font {
    Font {
        fallbacks: Some(FontFallbacks::from_fonts(vec![ARABIC.into(), DISPLAY.into()])),
        ..font(TEXT)
    }
}
