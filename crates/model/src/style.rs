//! The names of colours, icons, corners and spacing steps a project may use.
//!
//! These are a copy of the tokens of silka, because this crate does not depend
//! on it. When a token changes there, change it here too.

use crate::document::Preset;

/// A colour that follows the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorName {
    /// The name stored in the project, the same as in silka.
    pub token: &'static str,
    /// The name shown to the user.
    pub title: &'static str,
    /// `RRGGBBAA` for: Cupertino light, Cupertino dark, Tailwind light,
    /// Tailwind dark. Used to check contrast and to draw swatches.
    pub rgba: [u32; 4],
}

impl ColorName {
    /// The colour in one look.
    pub fn rgba(&self, preset: Preset, dark: bool) -> u32 {
        let base = match preset {
            Preset::Cupertino => 0,
            Preset::Tailwind => 2,
        };
        self.rgba[base + usize::from(dark)]
    }
}

/// Every theme colour.
pub const COLORS: &[ColorName] = &[
    ColorName {
        token: "background",
        title: "Background",
        rgba: [0xF2F2F7FF, 0x1C1C1EFF, 0xFFFFFFFF, 0x020617FF],
    },
    ColorName {
        token: "surface",
        title: "Surface",
        rgba: [0xFFFFFFFF, 0x2C2C2EFF, 0xF8FAFCFF, 0x0F172AFF],
    },
    ColorName {
        token: "surface_elevated",
        title: "Surface elevated",
        rgba: [0xFFFFFFFF, 0x3A3A3CFF, 0xFFFFFFFF, 0x1E293BFF],
    },
    ColorName {
        token: "surface_sunken",
        title: "Surface sunken",
        rgba: [0xE9E9EEFF, 0x141416FF, 0xF1F5F9FF, 0x020617FF],
    },
    ColorName {
        token: "surface_hover",
        title: "Surface hover",
        rgba: [0x7878801F, 0x7C7C801F, 0xF1F5F9FF, 0x1E293BFF],
    },
    ColorName {
        token: "surface_pressed",
        title: "Surface pressed",
        rgba: [0x78788033, 0x7C7C8033, 0xE2E8F0FF, 0x334155FF],
    },
    ColorName {
        token: "separator",
        title: "Separator",
        rgba: [0x3C3C434A, 0x545458A6, 0xE2E8F0FF, 0x1E293BFF],
    },
    ColorName {
        token: "border",
        title: "Border",
        rgba: [0xC6C6C8FF, 0x48484AFF, 0xCBD5E1FF, 0x334155FF],
    },
    ColorName {
        token: "label",
        title: "Text",
        rgba: [0x000000FF, 0xFFFFFFFF, 0x020617FF, 0xF8FAFCFF],
    },
    ColorName {
        token: "secondary_label",
        title: "Text, lighter",
        rgba: [0x3C3C4399, 0xEBEBF599, 0x64748BFF, 0x94A3B8FF],
    },
    ColorName {
        token: "tertiary_label",
        title: "Text, very light",
        rgba: [0x3C3C434D, 0xEBEBF54D, 0x94A3B8FF, 0x64748BFF],
    },
    ColorName {
        token: "disabled_label",
        title: "Text, switched off",
        rgba: [0x3C3C432E, 0xEBEBF52E, 0xCBD5E1FF, 0x475569FF],
    },
    ColorName {
        token: "accent",
        title: "Accent",
        rgba: [0x007AFFFF, 0x0A84FFFF, 0x2563EBFF, 0x3B82F6FF],
    },
    ColorName {
        token: "accent_hover",
        title: "Accent hover",
        rgba: [0x0069DBFF, 0x409CFFFF, 0x1D4ED8FF, 0x60A5FAFF],
    },
    ColorName {
        token: "accent_pressed",
        title: "Accent pressed",
        rgba: [0x0059B3FF, 0x66B2FFFF, 0x1E40AFFF, 0x93C5FDFF],
    },
    ColorName {
        token: "accent_muted",
        title: "Accent muted",
        rgba: [0x007AFF26, 0x0A84FF3D, 0xEFF6FFFF, 0x172554FF],
    },
    ColorName {
        token: "on_accent",
        title: "Text on accent",
        rgba: [0xFFFFFFFF, 0xFFFFFFFF, 0xF8FAFCFF, 0xF8FAFCFF],
    },
    ColorName {
        token: "destructive",
        title: "Danger",
        rgba: [0xFF3B30FF, 0xFF453AFF, 0xDC2626FF, 0xEF4444FF],
    },
    ColorName {
        token: "destructive_hover",
        title: "Danger, hovered",
        rgba: [0xE02D22FF, 0xFF6961FF, 0xB91C1CFF, 0xF87171FF],
    },
    ColorName {
        token: "on_destructive",
        title: "Text on danger",
        rgba: [0xFFFFFFFF, 0xFFFFFFFF, 0xF8FAFCFF, 0xF8FAFCFF],
    },
    ColorName {
        token: "success",
        title: "Success",
        rgba: [0x34C759FF, 0x30D158FF, 0x059669FF, 0x10B981FF],
    },
    ColorName {
        token: "warning",
        title: "Warning",
        rgba: [0xFF9500FF, 0xFF9F0AFF, 0xF59E0BFF, 0xFBBF24FF],
    },
    ColorName {
        token: "focus_ring",
        title: "Focus ring",
        rgba: [0x007AFF8C, 0x0A84FFA6, 0x3B82F68C, 0x60A5FAA6],
    },
    ColorName {
        token: "selection",
        title: "Selection",
        rgba: [0x007AFF40, 0x0A84FF59, 0xBFDBFEFF, 0x1E40AFFF],
    },
    ColorName {
        token: "scrim",
        title: "Shade behind dialogs",
        rgba: [0x00000033, 0x00000073, 0x02061766, 0x020617A6],
    },
];

/// Every icon that can be chosen, by its silka name.
pub const ICONS: &[&str] = &[
    "check",
    "chevron.up",
    "chevron.down",
    "chevron.left",
    "chevron.right",
    "close",
    "plus",
    "minus",
    "search",
    "menu",
    "ellipsis",
    "info",
    "warning",
    "trash",
    "star",
    "heart",
    "user",
    "calendar",
    "download",
    "upload",
    "sun",
    "moon",
    "bell",
];

/// Corner roundings: `(name, title)`.
pub const RADII: &[(&str, &str)] = &[
    ("none", "Square"),
    ("sm", "Small"),
    ("md", "Medium"),
    ("lg", "Large"),
    ("xl", "Extra large"),
    ("full", "Pill"),
];

/// The spacing steps of the theme. One step is [`STEP_POINTS`] points.
pub const SPACE_STEPS: &[f64] = &[
    0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 20.0, 24.0,
];

/// Points in one spacing step.
pub const STEP_POINTS: f64 = 4.0;

/// Finds a theme colour by name.
pub fn color(token: &str) -> Option<&'static ColorName> {
    COLORS.iter().find(|color| color.token == token)
}

/// Reads `#RGB` or `#RRGGBB` into `RRGGBBFF`.
pub fn parse_hex(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    if !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let long = match digits.len() {
        3 => digits.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => digits.to_string(),
        _ => return None,
    };
    let rgb = u32::from_str_radix(&long, 16).ok()?;
    Some((rgb << 8) | 0xFF)
}

/// Whether the text is a theme colour or a hex colour.
pub fn is_color(text: &str) -> bool {
    color(text).is_some() || parse_hex(text).is_some()
}

/// The value of a theme colour or a hex colour in one look.
pub fn resolve_color(text: &str, preset: Preset, dark: bool) -> Option<u32> {
    color(text)
        .map(|color| color.rgba(preset, dark))
        .or_else(|| parse_hex(text))
}

/// Draws one colour over another opaque one.
pub fn over(top: u32, bottom: u32) -> u32 {
    let alpha = f64::from(top & 0xFF) / 255.0;
    let mix = |shift: u32| {
        let a = f64::from((top >> shift) & 0xFF);
        let b = f64::from((bottom >> shift) & 0xFF);
        ((a * alpha + b * (1.0 - alpha)).round() as u32) << shift
    };
    mix(24) | mix(16) | mix(8) | 0xFF
}

/// The WCAG contrast of two opaque colours, from 1 to 21.
pub fn contrast(a: u32, b: u32) -> f64 {
    let light = |rgba: u32| {
        let channel = |shift: u32| {
            let value = f64::from((rgba >> shift) & 0xFF) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(24) + 0.7152 * channel(16) + 0.0722 * channel(8)
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colors_are_read() {
        assert_eq!(parse_hex("#fff"), Some(0xFFFF_FFFF));
        assert_eq!(parse_hex("#0A84FF"), Some(0x0A84_FFFF));
        for bad in ["fff", "#ff", "#ggg", "#+12", "#é1", ""] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn contrast_matches_the_standard() {
        assert!((contrast(0xFF, 0xFFFF_FFFF) - 21.0).abs() < 0.01);
        assert!((contrast(0xFFFF_FFFF, 0xFFFF_FFFF) - 1.0).abs() < 0.001);
        // Half-transparent black on white is mid grey.
        assert_eq!(over(0x0000_0080, 0xFFFF_FFFF), 0x7F7F_7FFF);
    }

    #[test]
    fn names_are_unique_and_labels_are_readable() {
        for (index, color) in COLORS.iter().enumerate() {
            assert!(COLORS[index + 1..].iter().all(|c| c.token != color.token));
        }
        for preset in [Preset::Cupertino, Preset::Tailwind] {
            for dark in [false, true] {
                let back = resolve_color("background", preset, dark).unwrap();
                let label = resolve_color("label", preset, dark).unwrap();
                assert!(contrast(over(label, back), back) > 7.0);
            }
        }
    }
}
