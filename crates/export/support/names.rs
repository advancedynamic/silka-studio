//! Icons and colours whose name is only known while the application runs.

use silka::paint::Color;
use silka::prelude::*;
use silka::theme::Token;

/// An icon by a name such as `chevron.right`.
pub fn icon_named(name: &str) -> Option<IconName> {
    Some(match name {
        "check" => IconName::Check,
        "chevron.up" => IconName::ChevronUp,
        "chevron.down" => IconName::ChevronDown,
        "chevron.left" => IconName::ChevronLeft,
        "chevron.right" => IconName::ChevronRight,
        "close" => IconName::Close,
        "plus" => IconName::Plus,
        "minus" => IconName::Minus,
        "search" => IconName::Search,
        "menu" => IconName::Menu,
        "ellipsis" => IconName::Ellipsis,
        "info" => IconName::Info,
        "warning" => IconName::Warning,
        "trash" => IconName::Trash,
        "star" => IconName::Star,
        "heart" => IconName::Heart,
        "user" => IconName::User,
        "calendar" => IconName::Calendar,
        "download" => IconName::Download,
        "upload" => IconName::Upload,
        "sun" => IconName::Sun,
        "moon" => IconName::Moon,
        "bell" => IconName::Bell,
        _ => return None,
    })
}

/// A colour of the theme such as `accent`, or one such as `#2F6FED`.
pub fn color_named(name: &str) -> Option<Color> {
    if let Some(hex) = name.strip_prefix('#') {
        let number = u32::from_str_radix(hex, 16).ok()?;
        return match hex.len() {
            6 => Some(Color::hex(number)),
            // `#F80` is short for `#FF8800`.
            3 => Some(Color::hex(
                (number & 0xF00) * 0x1100 + (number & 0xF0) * 0x110 + (number & 0xF) * 0x11,
            )),
            _ => None,
        };
    }
    let token = match name {
        "background" => ColorToken::Background,
        "surface" => ColorToken::Surface,
        "surface_elevated" => ColorToken::SurfaceElevated,
        "surface_sunken" => ColorToken::SurfaceSunken,
        "surface_hover" => ColorToken::SurfaceHover,
        "surface_pressed" => ColorToken::SurfacePressed,
        "separator" => ColorToken::Separator,
        "border" => ColorToken::Border,
        "label" => ColorToken::Label,
        "secondary_label" => ColorToken::SecondaryLabel,
        "tertiary_label" => ColorToken::TertiaryLabel,
        "disabled_label" => ColorToken::DisabledLabel,
        "accent" => ColorToken::Accent,
        "accent_hover" => ColorToken::AccentHover,
        "accent_pressed" => ColorToken::AccentPressed,
        "accent_muted" => ColorToken::AccentMuted,
        "on_accent" => ColorToken::OnAccent,
        "destructive" => ColorToken::Destructive,
        "destructive_hover" => ColorToken::DestructiveHover,
        "on_destructive" => ColorToken::OnDestructive,
        "success" => ColorToken::Success,
        "warning" => ColorToken::Warning,
        "focus_ring" => ColorToken::FocusRing,
        "selection" => ColorToken::Selection,
        "scrim" => ColorToken::Scrim,
        _ => return None,
    };
    Some(token.resolve(&active_theme()))
}
