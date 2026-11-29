//! The fonts rinpdf sets text in, bundled with it: STIX Two Text and Noto
//! Sans Mono, which cover Latin (Vietnamese included), Greek and Cyrillic,
//! and Noto Serif CJK JP, which sets the Chinese, Japanese and Korean they
//! lack. Text is shaped by HarfBuzz's rules (harfrust), so it is kerned; a
//! character no font has shows as the missing-glyph box. A PDF embeds the
//! glyphs it uses of each font.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use harfrust::{Buffer, Direction, ShapeOptions, ShaperFont};
use read_fonts::TableProvider;
use read_fonts::model::Font as Face;
use subsetter::GlyphRemapper;

use crate::pdf::{Descriptor, FontFile};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Font {
    Regular,
    Bold,
    Italic,
    BoldItalic,
    Mono,
    /// Noto Serif CJK, for what the others lack.
    CjkRegular,
    CjkBold,
}

impl Font {
    pub const ALL: [Font; 7] =
        [Self::Regular, Self::Bold, Self::Italic, Self::BoldItalic, Self::Mono, Self::CjkRegular, Self::CjkBold];

    /// The text face for text that is `bold`, `italic`, both or neither.
    pub fn styled(bold: bool, italic: bool) -> Self {
        match (bold, italic) {
            (false, false) => Self::Regular,
            (true, false) => Self::Bold,
            (false, true) => Self::Italic,
            (true, true) => Self::BoldItalic,
        }
    }

    pub fn is_bold(self) -> bool {
        matches!(self, Self::Bold | Self::BoldItalic)
    }

    pub fn is_italic(self) -> bool {
        matches!(self, Self::Italic | Self::BoldItalic)
    }

    /// The font's PostScript name.
    fn base_name(self) -> &'static str {
        match self {
            Self::Regular => "STIXTwoText-Regular",
            Self::Bold => "STIXTwoText-Bold",
            Self::Italic => "STIXTwoText-Italic",
            Self::BoldItalic => "STIXTwoText-BoldItalic",
            Self::Mono => "NotoSansMono-Regular",
            Self::CjkRegular => "NotoSerifCJKjp-Regular",
            Self::CjkBold => "NotoSerifCJKjp-Bold",
        }
    }

    /// The name a page's content selects it by.
    pub fn resource(self) -> &'static str {
        match self {
            Self::Regular => "F1",
            Self::Bold => "F2",
            Self::Italic => "F3",
            Self::BoldItalic => "F4",
            Self::Mono => "F5",
            Self::CjkRegular => "F6",
            Self::CjkBold => "F7",
        }
    }

    /// The font file.
    fn data(self) -> &'static [u8] {
        match self {
            Self::Regular => include_bytes!("../fonts/STIXTwoText-Regular.ttf"),
            Self::Bold => include_bytes!("../fonts/STIXTwoText-Bold.ttf"),
            Self::Italic => include_bytes!("../fonts/STIXTwoText-Italic.ttf"),
            Self::BoldItalic => include_bytes!("../fonts/STIXTwoText-BoldItalic.ttf"),
            Self::Mono => include_bytes!("../fonts/NotoSansMono-Regular.ttf"),
            Self::CjkRegular => include_bytes!("../fonts/NotoSerifCJKjp-Regular.otf"),
            Self::CjkBold => include_bytes!("../fonts/NotoSerifCJKjp-Bold.otf"),
        }
    }

    /// The font for the characters this one lacks.
    fn fallback(self) -> Option<Font> {
        match self {
            Self::Regular | Self::Italic | Self::Mono => Some(Self::CjkRegular),
            Self::Bold | Self::BoldItalic => Some(Self::CjkBold),
            Self::CjkRegular | Self::CjkBold => None,
        }
    }

    /// `text` in pieces, each with the font that sets it: this one, or its
    /// fallback for the characters this one lacks and the fallback has. A
    /// combining mark or a space goes with what comes before it.
    pub fn segments(self, text: &str) -> Vec<(&str, Font)> {
        let own = self.face().charmap();
        let fallback = self.fallback().map(|f| (f, f.face().charmap()));
        let mut out = Vec::new();
        let (mut start, mut current) = (0, None);
        for (i, c) in text.char_indices() {
            let font = match &fallback {
                _ if is_mark(c) || c.is_whitespace() => current.unwrap_or(self),
                Some((f, map)) if own.map_unicode(c).is_none() && map.map_unicode(c).is_some() => *f,
                _ => self,
            };
            if current != Some(font) {
                if let Some(cur) = current {
                    out.push((&text[start..i], cur));
                }
                (start, current) = (i, Some(font));
            }
        }
        if let Some(cur) = current {
            out.push((&text[start..], cur));
        }
        out
    }

    fn face(self) -> &'static Face {
        static FACES: OnceLock<[Face; 7]> = OnceLock::new();
        let faces = FACES.get_or_init(|| Font::ALL.map(|f| Face::new(f.data(), 0).expect("a bundled font")));
        &faces[self as usize]
    }

    /// Thousandths of the font size in each of the font's units.
    fn scale(self) -> f32 {
        1000.0 / f32::from(self.face().units_per_em())
    }

    /// The glyphs that set `text`, left to right.
    pub fn shape(self, text: &str) -> Shaped {
        let face = self.face();
        let mut buffer = Buffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        // Right-to-left scripts are not supported: text is set in the order
        // it is written.
        buffer.set_direction(Direction::LeftToRight);
        // It fails only on a buffer that is already shaped.
        let _ = harfrust::shape(&ShaperFont::new(face), &mut buffer, ShapeOptions::new());
        let scale = self.scale();
        let infos = buffer.glyph_infos();
        let mut glyphs = Vec::with_capacity(infos.len());
        for (i, (info, pos)) in infos.iter().zip(buffer.glyph_positions()).enumerate() {
            let start = info.cluster as usize;
            let first = i == 0 || infos[i - 1].cluster != info.cluster;
            let text = if first {
                let end = infos[i..].iter().map(|g| g.cluster as usize).find(|&c| c != start).unwrap_or(text.len());
                text.get(start..end).unwrap_or_default()
            } else {
                ""
            };
            glyphs.push(Glyph {
                id: info.glyph_id as u16,
                advance: pos.x_advance as f32 * scale,
                offset: (pos.x_offset as f32 * scale, pos.y_offset as f32 * scale),
                text: text.to_owned(),
            });
        }
        Shaped { glyphs }
    }

    /// How wide `text` is, set at `size` points.
    pub fn width(self, text: &str, size: f32) -> f32 {
        self.shape(text).width(size)
    }

    /// The width the font gives `glyph`, in thousandths of the font size.
    pub fn advance(self, glyph: u16) -> f32 {
        self.face().glyph_metrics().h_advance(glyph.into()) * self.scale()
    }

    /// The font's space, which shows nothing but copies as a space.
    pub fn space(self) -> Glyph {
        let id = self.face().charmap().map_unicode(' ').map_or(0, |g| g.to_u32() as u16);
        Glyph { id, advance: self.advance(id), offset: (0.0, 0.0), text: " ".into() }
    }

    /// What the PDF says of the font, in thousandths of the font size.
    fn descriptor(self) -> Descriptor {
        let tables = self.face().tables();
        let scale = self.scale();
        let units = |v: i16| f32::from(v) * scale;
        let (head, hhea) = (tables.head().ok(), tables.hhea().ok());
        let bbox = head.map_or([0.0; 4], |h| [h.x_min(), h.y_min(), h.x_max(), h.y_max()].map(units));
        let cap_height = tables.os2().ok().and_then(|o| o.s_cap_height()).map_or(700.0, units);
        let italic_angle = tables.post().map_or(0.0, |p| p.italic_angle().to_f32());
        // Fixed-pitch or serif; symbolic (beyond Adobe's Latin set) or
        // not; italic.
        let mut flags = match self {
            Self::Mono => 32 | 1,
            Self::CjkRegular | Self::CjkBold => 4 | 2,
            _ => 32 | 2,
        };
        if self.is_italic() {
            flags |= 64;
        }
        Descriptor {
            flags,
            bbox,
            italic_angle,
            ascent: hhea.as_ref().map_or(800.0, |h| units(h.ascender().to_i16())),
            descent: hhea.as_ref().map_or(-200.0, |h| units(h.descender().to_i16())),
            cap_height,
        }
    }
}

/// Whether `c` is a combining mark, drawn over or under the character
/// before it.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{20d0}'..='\u{20ff}' | '\u{fe20}'..='\u{fe2f}')
}

/// Glyphs that set a run of text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shaped {
    pub glyphs: Vec<Glyph>,
}

impl Shaped {
    /// How wide the glyphs are, set at `size` points.
    pub fn width(&self, size: f32) -> f32 {
        self.glyphs.iter().map(|g| g.advance).sum::<f32>() * size / 1000.0
    }
}

/// A glyph placed by shaping. Lengths are in thousandths of the font size.
#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    /// The glyph's number in its font; 0 is the missing-glyph box.
    pub id: u16,
    /// How far the next glyph starts after it.
    pub advance: f32,
    /// Where it is drawn, right and up from where it starts.
    pub offset: (f32, f32),
    /// The text it shows: its cluster's, on the cluster's first glyph, and
    /// nothing on the others.
    pub text: String,
}

/// The glyphs a document uses of each font, numbered for its PDF: a font's
/// glyphs are renumbered from 0 in its subset.
#[derive(Debug, Default)]
pub struct Used {
    fonts: BTreeMap<Font, UsedFont>,
}

#[derive(Debug, Default)]
struct UsedFont {
    glyphs: GlyphRemapper,
    /// The text each glyph shows, by its number in the subset.
    text: BTreeMap<u16, String>,
}

impl Used {
    /// The number `glyph` of `font` has in the PDF, remembering it and the
    /// text it shows. The missing-glyph box stands for any character, so it
    /// shows U+FFFD, the replacement character.
    pub fn code(&mut self, font: Font, glyph: &Glyph) -> u16 {
        let used = self.fonts.entry(font).or_default();
        let code = used.glyphs.remap(glyph.id);
        if code == 0 {
            used.text.insert(0, "\u{fffd}".into());
        } else if !glyph.text.is_empty() {
            used.text.entry(code).or_insert_with(|| glyph.text.clone());
        }
        code
    }

    /// The fonts to embed: each one's glyphs that the document uses.
    pub fn files(&self) -> Vec<FontFile> {
        self.fonts
            .iter()
            .map(|(&font, used)| {
                let data = subsetter::subset(font.data(), 0, &used.glyphs).expect("a bundled font subsets");
                let originals: Vec<u16> = used.glyphs.remapped_gids().collect();
                FontFile {
                    resource: font.resource(),
                    name: format!("{}+{}", tag(&originals), font.base_name()),
                    descriptor: font.descriptor(),
                    widths: originals.iter().map(|&g| font.advance(g)).collect(),
                    text: used.text.iter().map(|(&code, text)| (code, text.clone())).collect(),
                    cff: data.starts_with(b"OTTO"),
                    data,
                }
            })
            .collect()
    }
}

/// The six capital letters a subset's name starts with, telling subsets of
/// the same font apart: they follow from its glyphs.
fn tag(glyphs: &[u16]) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for g in glyphs {
        for b in g.to_be_bytes() {
            hash = (hash ^ u32::from(b)).wrapping_mul(0x0100_0193);
        }
    }
    (0..6)
        .map(|_| {
            let c = char::from(b'A' + (hash % 26) as u8);
            hash /= 26;
            c
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_font_loads_and_subsets() {
        let mut used = Used::default();
        for f in Font::ALL {
            let shaped = f.shape("Aa");
            assert!(shaped.glyphs.iter().all(|g| g.id != 0), "{f:?}");
            for g in &shaped.glyphs {
                used.code(f, g);
            }
        }
        let files = used.files();
        assert_eq!(files.len(), Font::ALL.len());
        for file in &files {
            let cjk = file.name.contains("CJK");
            assert_eq!(file.cff, cjk, "{}", file.name);
            assert!(file.data.starts_with(if cjk { b"OTTO" } else { &[0, 1, 0, 0] }), "{}", file.name);
        }
    }

    #[test]
    fn measures_shaped_text() {
        // Noto Sans Mono is 600 thousandths throughout.
        assert_eq!(Font::Mono.width("Hi", 10.0), 12.0);
        assert!(Font::Bold.width("Hi", 10.0) > Font::Regular.width("Hi", 10.0));
        // Kerning brings A and V closer than their own widths.
        let av = Font::Regular.shape("AV");
        assert!(av.glyphs[0].advance < Font::Regular.advance(av.glyphs[0].id));
    }

    #[test]
    fn sets_vietnamese_greek_and_cyrillic() {
        for text in ["Tiếng Việt: ơ ư ă đ", "Ελληνικά", "Кириллица"] {
            for f in Font::ALL {
                assert!(f.shape(text).glyphs.iter().all(|g| g.id != 0), "{f:?} {text}");
            }
        }
    }

    #[test]
    fn cjk_comes_from_the_fallback() {
        assert_eq!(
            Font::Regular.segments("日本語 and 中文、한국어"),
            [("日本語 ", Font::CjkRegular), ("and ", Font::Regular), ("中文、한국어", Font::CjkRegular)]
        );
        assert_eq!(Font::BoldItalic.segments("x漢"), [("x", Font::BoldItalic), ("漢", Font::CjkBold)]);
        assert_eq!(
            Font::Mono.segments("a = \"字\""),
            [("a = \"", Font::Mono), ("字", Font::CjkRegular), ("\"", Font::Mono)]
        );
        assert_eq!(Font::Regular.segments("e\u{301}"), [("e\u{301}", Font::Regular)], "a mark stays with its letter");
        for text in ["日本語のかなカナ", "中文简体字", "한국어"] {
            assert!(Font::CjkRegular.shape(text).glyphs.iter().all(|g| g.id != 0), "{text}");
        }
    }

    #[test]
    fn a_missing_character_is_the_box_and_keeps_its_text() {
        // Neither font has a private-use character.
        assert_eq!(Font::Regular.segments("a\u{f8ff}b"), [("a\u{f8ff}b", Font::Regular)]);
        let glyphs = Font::Regular.shape("a漢b").glyphs;
        assert_eq!(glyphs[1].id, 0);
        let texts: Vec<&str> = glyphs.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(texts, ["a", "漢", "b"]);
    }

    #[test]
    fn a_cluster_of_glyphs_shows_its_text_once() {
        // e and a combining circumflex and acute: one character's worth of
        // text, however many glyphs set it.
        let glyphs = Font::Regular.shape("e\u{302}\u{301}x").glyphs;
        let texts: String = glyphs.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(texts, "e\u{302}\u{301}x");
        assert!(glyphs.iter().all(|g| g.id != 0));
    }

    #[test]
    fn the_box_shows_the_replacement_character() {
        let mut used = Used::default();
        for g in &Font::Regular.shape("漢字").glyphs {
            assert_eq!(used.code(Font::Regular, g), 0);
        }
        assert_eq!(used.files()[0].text, [(0, "\u{fffd}".to_owned())]);
    }

    #[test]
    fn numbers_glyphs_for_the_subset_from_zero() {
        let mut used = Used::default();
        let shaped = Font::Regular.shape("abba");
        let codes: Vec<u16> = shaped.glyphs.iter().map(|g| used.code(Font::Regular, g)).collect();
        assert_eq!(codes, [1, 2, 2, 1], "0 is the missing-glyph box");
        let files = used.files();
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert!(file.name.ends_with("+STIXTwoText-Regular"));
        assert_eq!(file.name.find('+'), Some(6));
        assert_eq!(file.widths.len(), 3);
        assert_eq!(file.text, [(1, "a".to_owned()), (2, "b".to_owned())]);
        assert!(file.data.len() < Font::Regular.data().len() / 10, "{} bytes", file.data.len());
    }
}
