//! Colors as the editor takes and shows them: what the color picker
//! accepts, and the text color that reads on a background. The color
//! itself is rinc's.

pub use rinc::Color;

/// Text on a dark background ([`is_dark`]).
pub const LIGHT_TEXT: &str = "#f6f8fa";

/// The color the user typed in the color picker; `None` if it is not a
/// color. Looser than Rin, which [`to_hex`] writes it in: names in any
/// case, `#rgb`, `#rgba`, `rgb(r, g, b)` and `rgba(r, g, b, a)` too.
pub fn parse(s: &str) -> Option<Color> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    let lower = s.to_ascii_lowercase();
    if let Some(args) = lower.strip_prefix("rgba(").or_else(|| lower.strip_prefix("rgb(")) {
        return parse_rgb_args(args.strip_suffix(')')?);
    }
    Color::parse(&lower)
}

/// Text that reads on `c` as a background: dark on a light color, light
/// on a dark one. `None` for a mostly see-through color, which takes the
/// page's look.
pub fn text_on(c: Color) -> Option<&'static str> {
    if c.a < 128 {
        return None;
    }
    Some(if is_dark(c) { LIGHT_TEXT } else { "#1f2328" })
}

/// Whether `c` is an opaque background light text reads better on.
pub fn is_dark(c: Color) -> bool {
    // Relative luminance (WCAG); the midpoint of contrast with black
    // and with white is about 0.18.
    let lin = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    c.a >= 128 && 0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b) <= 0.18
}

/// `#rrggbb`, or `#rrggbbaa` when not opaque: as Rin writes it.
pub fn to_hex(c: Color) -> String {
    if c.a == 255 {
        format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a)
    }
}

fn parse_hex(hex: &str) -> Option<Color> {
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok().map(|d| d * 17);
    let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    match hex.len() {
        3 => Some(Color::rgb(digit(0)?, digit(1)?, digit(2)?)),
        4 => Some(Color { a: digit(3)?, ..Color::rgb(digit(0)?, digit(1)?, digit(2)?) }),
        6 => Some(Color::rgb(pair(0)?, pair(2)?, pair(4)?)),
        8 => Some(Color { a: pair(6)?, ..Color::rgb(pair(0)?, pair(2)?, pair(4)?) }),
        _ => None,
    }
}

fn parse_rgb_args(args: &str) -> Option<Color> {
    let parts: Vec<&str> = args.split(',').map(str::trim).collect();
    if !(parts.len() == 3 || parts.len() == 4) {
        return None;
    }
    let channel = |p: &str| -> Option<u8> {
        if let Some(pct) = p.strip_suffix('%') {
            let v: f64 = pct.trim().parse().ok()?;
            (0.0..=100.0).contains(&v).then(|| (v * 2.55).round() as u8)
        } else {
            p.parse::<u8>().ok()
        }
    };
    let alpha = |p: &str| -> Option<u8> {
        if let Some(pct) = p.strip_suffix('%') {
            let v: f64 = pct.trim().parse().ok()?;
            (0.0..=100.0).contains(&v).then(|| (v * 2.55).round() as u8)
        } else {
            let v: f64 = p.parse().ok()?;
            (0.0..=1.0).contains(&v).then(|| (v * 255.0).round() as u8)
        }
    };
    let a = if parts.len() == 4 { alpha(parts[3])? } else { 255 };
    Some(Color { r: channel(parts[0])?, g: channel(parts[1])?, b: channel(parts[2])?, a })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_reads_on_any_background() {
        let on = |s: &str| text_on(parse(s).unwrap());
        assert_eq!(on("#d4f7d4"), Some("#1f2328"));
        assert_eq!(on("yellow"), Some("#1f2328"));
        assert_eq!(on("navy"), Some("#f6f8fa"));
        assert_eq!(on("#ff0000"), Some("#1f2328"));
        assert_eq!(on("#00000040"), None);
    }

    #[test]
    fn parses_names_case_insensitively() {
        assert_eq!(parse("Red"), Some(Color::rgb(255, 0, 0)));
        assert_eq!(parse("teal"), Some(Color::rgb(0, 128, 128)));
        assert_eq!(parse("hello"), None);
    }

    #[test]
    fn parses_hex_forms() {
        assert_eq!(parse("#e33"), Some(Color::rgb(0xee, 0x33, 0x33)));
        assert_eq!(parse("#e03e3e"), Some(Color::rgb(0xe0, 0x3e, 0x3e)));
        assert_eq!(parse("#e03e3e80").map(|c| c.a), Some(0x80));
        assert_eq!(parse("#e3").map(|c| c.a), None);
        assert_eq!(parse("#gg0000"), None);
    }

    #[test]
    fn parses_rgb_functions() {
        assert_eq!(parse("rgb(224, 62, 62)"), Some(Color::rgb(224, 62, 62)));
        assert_eq!(parse("RGB(224,62,62)"), Some(Color::rgb(224, 62, 62)));
        assert_eq!(parse("rgba(0, 0, 0, 0.5)").map(|c| c.a), Some(128));
        assert_eq!(parse("rgb(100%, 0%, 0%)"), Some(Color::rgb(255, 0, 0)));
        assert_eq!(parse("rgb(256, 0, 0)"), None);
        assert_eq!(parse("rgb(1, 2)"), None);
    }

    #[test]
    fn formats_hex() {
        assert_eq!(to_hex(Color::rgb(255, 0, 16)), "#ff0010");
        assert_eq!(to_hex(Color { a: 0x80, ..Color::rgb(0, 0, 0) }), "#00000080");
    }
}
