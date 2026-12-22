//! A MiniMessage-style chat format (Paper's `MiniMessage`), without extra dependencies.
//!
//! Supported tags: colour names (`<red>`, `<dark_blue>`, ...), `<#rrggbb>`, `<color:#rrggbb>`,
//! `<bold>`/`<b>`, `<italic>`/`<i>`/`<em>`, `<underlined>`/`<u>`, `<strikethrough>`/`<st>`,
//! `<obfuscated>`/`<obf>`, `<reset>`, `<gradient:#from:#to>` and `<rainbow>`.
//! Close tags (`</red>`) are optional at the end of the text. `\<` writes a literal `<`.
//! Unknown tags are kept as plain text. Click/hover tags are not supported.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::mini_message;
//!
//! let c = mini_message::parse("<gradient:#ff0000:#0000ff>RocketMC</gradient> <bold>rocks</bold>");
//! player.send_message(&c);
//! ```

use crate::text::TextComponent;

const SECTION: char = '\u{a7}';

static NAMED: [(&str, char, (u8, u8, u8)); 16] = [
    ("black", '0', (0, 0, 0)),
    ("dark_blue", '1', (0, 0, 170)),
    ("dark_green", '2', (0, 170, 0)),
    ("dark_aqua", '3', (0, 170, 170)),
    ("dark_red", '4', (170, 0, 0)),
    ("dark_purple", '5', (170, 0, 170)),
    ("gold", '6', (255, 170, 0)),
    ("gray", '7', (170, 170, 170)),
    ("dark_gray", '8', (85, 85, 85)),
    ("blue", '9', (85, 85, 255)),
    ("green", 'a', (85, 255, 85)),
    ("aqua", 'b', (85, 255, 255)),
    ("red", 'c', (255, 85, 85)),
    ("light_purple", 'd', (255, 85, 255)),
    ("yellow", 'e', (255, 255, 85)),
    ("white", 'f', (255, 255, 255)),
];

type Rgb = (u8, u8, u8);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fmt {
    Bold,
    Italic,
    Underlined,
    Strike,
    Obfuscated,
}

impl Fmt {
    const fn code(self) -> char {
        match self {
            Self::Bold => 'l',
            Self::Italic => 'o',
            Self::Underlined => 'n',
            Self::Strike => 'm',
            Self::Obfuscated => 'k',
        }
    }
}

#[derive(Clone, Copy)]
enum Paint {
    Solid(Rgb),
    Gradient { from: Rgb, to: Rgb, total: usize },
    Rainbow,
}

#[derive(Clone)]
struct Frame {
    name: &'static str,
    paint: Option<Paint>,
    fmt: Option<Fmt>,
    seen: usize,
}

enum Token<'a> {
    Text(String),
    Tag { raw: &'a str, body: &'a str },
}

fn tokenize(input: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    while i < input.len() {
        let rest = &input[i..];
        let Some(c) = rest.chars().next() else { break };
        if c == '\\' && rest[1..].starts_with('<') {
            text.push('<');
            i += 2;
        } else if c == '<' {
            if let Some(end) = rest.find('>') {
                let body = &rest[1..end];
                let looks_like_tag =
                    !body.is_empty() && !body.contains('<') && !body.contains(char::is_whitespace);
                if looks_like_tag {
                    if !text.is_empty() {
                        out.push(Token::Text(std::mem::take(&mut text)));
                    }
                    out.push(Token::Tag {
                        raw: &rest[..=end],
                        body,
                    });
                    i += end + 1;
                    continue;
                }
            }
            text.push('<');
            i += 1;
        } else {
            if c != SECTION {
                text.push(c);
            }
            i += c.len_utf8();
        }
    }
    if !text.is_empty() {
        out.push(Token::Text(text));
    }
    out
}

fn parse_hex(s: &str) -> Option<Rgb> {
    let s = s.strip_prefix('#')?;
    if s.len() != 6 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn color_by_name(name: &str) -> Option<Rgb> {
    let name = if name == "grey" {
        "gray"
    } else if name == "dark_grey" {
        "dark_gray"
    } else {
        name
    };
    NAMED
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, _, rgb)| *rgb)
}

fn fmt_by_name(name: &str) -> Option<(&'static str, Fmt)> {
    Some(match name {
        "bold" | "b" => ("bold", Fmt::Bold),
        "italic" | "i" | "em" => ("italic", Fmt::Italic),
        "underlined" | "u" => ("underlined", Fmt::Underlined),
        "strikethrough" | "st" => ("strikethrough", Fmt::Strike),
        "obfuscated" | "obf" => ("obfuscated", Fmt::Obfuscated),
        _ => return None,
    })
}

fn color_tag_name(name: &str) -> &'static str {
    NAMED
        .iter()
        .find(|(n, _, _)| *n == name)
        .map_or("color", |(n, _, _)| *n)
}

fn text_len(tokens: &[Token<'_>]) -> usize {
    tokens
        .iter()
        .map(|t| {
            if let Token::Text(s) = t {
                s.chars().count()
            } else {
                0
            }
        })
        .sum()
}

fn push_hex(out: &mut String, (r, g, b): Rgb) {
    out.push(SECTION);
    out.push('x');
    for h in format!("{r:02x}{g:02x}{b:02x}").chars() {
        out.push(SECTION);
        out.push(h);
    }
}

fn lerp(a: u8, b: u8, t: f64) -> u8 {
    (f64::from(a) + (f64::from(b) - f64::from(a)) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

fn hsv_to_rgb(h: f64) -> Rgb {
    let h = h.rem_euclid(360.0) / 60.0;
    let x = 1.0 - (h % 2.0 - 1.0).abs();
    let (r, g, b) = match h as u32 {
        0 => (1.0, x, 0.0),
        1 => (x, 1.0, 0.0),
        2 => (0.0, 1.0, x),
        3 => (0.0, x, 1.0),
        4 => (x, 0.0, 1.0),
        _ => (1.0, 0.0, x),
    };
    ((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

fn paint_at(frame: &mut Frame) -> Option<Rgb> {
    let idx = frame.seen;
    frame.seen += 1;
    match frame.paint? {
        Paint::Solid(c) => Some(c),
        Paint::Gradient { from, to, total } => {
            let t = if total <= 1 {
                0.0
            } else {
                idx as f64 / (total - 1) as f64
            };
            Some((
                lerp(from.0, to.0, t),
                lerp(from.1, to.1, t),
                lerp(from.2, to.2, t),
            ))
        }
        Paint::Rainbow => Some(hsv_to_rgb(idx as f64 * 20.0)),
    }
}

/// Parses MiniMessage text into a legacy `§`-coded string.
#[must_use]
pub fn to_legacy(input: &str) -> String {
    let tokens = tokenize(input);
    let mut out = String::new();
    let mut stack: Vec<Frame> = Vec::new();

    for (idx, token) in tokens.iter().enumerate() {
        match token {
            Token::Text(text) => {
                for ch in text.chars() {
                    // Innermost paint wins; formats accumulate.
                    let mut color = None;
                    if let Some(frame) = stack.iter_mut().rev().find(|f| f.paint.is_some()) {
                        color = paint_at(frame);
                    }
                    out.push(SECTION);
                    out.push('r');
                    if let Some(c) = color {
                        push_hex(&mut out, c);
                    }
                    let mut done: Vec<Fmt> = Vec::new();
                    for f in stack.iter().filter_map(|f| f.fmt) {
                        if !done.contains(&f) {
                            done.push(f);
                            out.push(SECTION);
                            out.push(f.code());
                        }
                    }
                    out.push(ch);
                }
            }
            Token::Tag { raw, body } => {
                let lower = body.to_ascii_lowercase();
                if lower == "reset" {
                    stack.clear();
                } else if let Some(name) = lower.strip_prefix('/') {
                    let key = name.split(':').next().unwrap_or(name);
                    let pos = stack.iter().rposition(|f| {
                        f.name == key
                            || (key.starts_with('#') && f.name == "color")
                            || fmt_by_name(key).is_some_and(|(n, _)| n == f.name)
                            || (f.name == "color"
                                && (key == "color" || color_by_name(key).is_some()))
                            || (color_by_name(key).is_some() && f.name == color_tag_name(key))
                    });
                    match pos {
                        Some(p) => stack.truncate(p),
                        None => push_literal(&mut out, raw),
                    }
                } else if let Some(rgb) = parse_hex(&lower) {
                    stack.push(Frame {
                        name: "color",
                        paint: Some(Paint::Solid(rgb)),
                        fmt: None,
                        seen: 0,
                    });
                } else if let Some(rgb) = lower
                    .strip_prefix("color:")
                    .or_else(|| lower.strip_prefix("colour:"))
                    .or_else(|| lower.strip_prefix("c:"))
                    .and_then(|v| parse_hex(v).or_else(|| color_by_name(v)))
                {
                    stack.push(Frame {
                        name: "color",
                        paint: Some(Paint::Solid(rgb)),
                        fmt: None,
                        seen: 0,
                    });
                } else if let Some(rgb) = color_by_name(&lower) {
                    stack.push(Frame {
                        name: color_tag_name(&lower),
                        paint: Some(Paint::Solid(rgb)),
                        fmt: None,
                        seen: 0,
                    });
                } else if let Some((name, fmt)) = fmt_by_name(&lower) {
                    stack.push(Frame {
                        name,
                        paint: None,
                        fmt: Some(fmt),
                        seen: 0,
                    });
                } else if lower == "rainbow" {
                    stack.push(Frame {
                        name: "rainbow",
                        paint: Some(Paint::Rainbow),
                        fmt: None,
                        seen: 0,
                    });
                } else if let Some(args) = lower.strip_prefix("gradient:") {
                    let mut parts = args.split(':');
                    let from = parts
                        .next()
                        .and_then(|v| parse_hex(v).or_else(|| color_by_name(v)));
                    let to = parts
                        .next()
                        .and_then(|v| parse_hex(v).or_else(|| color_by_name(v)));
                    if let (Some(from), Some(to)) = (from, to) {
                        let total = text_len_until_close(&tokens[idx + 1..], "gradient");
                        stack.push(Frame {
                            name: "gradient",
                            paint: Some(Paint::Gradient { from, to, total }),
                            fmt: None,
                            seen: 0,
                        });
                    } else {
                        push_literal(&mut out, raw);
                    }
                } else {
                    push_literal(&mut out, raw);
                }
            }
        }
    }
    out
}

fn push_literal(out: &mut String, raw: &str) {
    for ch in raw.chars() {
        out.push(SECTION);
        out.push('r');
        out.push(ch);
    }
}

fn text_len_until_close(rest: &[Token<'_>], name: &str) -> usize {
    let close = format!("/{name}");
    let end = rest
        .iter()
        .position(|t| matches!(t, Token::Tag { body, .. } if body.eq_ignore_ascii_case(&close)))
        .unwrap_or(rest.len());
    text_len(&rest[..end])
}

/// Parses MiniMessage text into a [`TextComponent`].
#[must_use]
pub fn parse(input: &str) -> TextComponent {
    TextComponent::from_legacy_string_with_code(&to_legacy(input), SECTION)
}

/// Removes every recognised tag and returns the plain text.
#[must_use]
pub fn strip_tags(input: &str) -> String {
    crate::messages::strip_color_codes(&to_legacy(input))
        .chars()
        .collect()
}

/// Escapes `<` so that user-supplied text is shown literally by [`parse`].
#[must_use]
pub fn escape(input: &str) -> String {
    input.replace('<', "\\<")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_to_plain_text() {
        assert_eq!(strip_tags("<red>Hi <bold>there</bold></red>!"), "Hi there!");
        assert_eq!(strip_tags("a \\<red> b"), "a <red> b");
        assert_eq!(strip_tags("<nope>x"), "<nope>x");
    }

    #[test]
    fn gradient_changes_per_character() {
        let s = to_legacy("<gradient:#000000:#ffffff>ab</gradient>");
        assert!(s.contains("\u{a7}x\u{a7}0\u{a7}0\u{a7}0\u{a7}0\u{a7}0\u{a7}0a"));
        assert!(s.contains("\u{a7}x\u{a7}f\u{a7}f\u{a7}f\u{a7}f\u{a7}f\u{a7}fb"));
    }

    #[test]
    fn named_color_and_close() {
        let s = to_legacy("<red>a</red>b");
        assert!(s.contains("\u{a7}x\u{a7}f\u{a7}f\u{a7}5\u{a7}5\u{a7}5\u{a7}5a"));
        assert!(s.ends_with("\u{a7}rb"));
    }
}
