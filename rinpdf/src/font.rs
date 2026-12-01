//! The fonts rinpdf sets text in, bundled with it: STIX Two Text and Noto
//! Sans Mono, which cover Latin (Vietnamese included), Greek and Cyrillic,
//! and Noto Serif CJK JP, which sets the Chinese, Japanese and Korean they
//! lack; and STIX Two Math, for formulas. Text is shaped by HarfBuzz's rules (harfrust), so it is kerned; a
//! character no font has shows as the missing-glyph box. A PDF embeds the
//! glyphs it uses of each font.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use harfrust::{Buffer, Direction, ShapeOptions, ShaperFont};
use read_fonts::TableProvider;
use read_fonts::model::{Blob, Font as Face};
use subsetter::GlyphRemapper;

use crate::doc::{FaceFile, Family};
use crate::pdf::{Descriptor, FontFile};
use read_fonts::types::NameId;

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
    /// STIX Two Math, for formulas.
    Math,
}

impl Font {
    pub const ALL: [Font; 8] = [
        Self::Regular,
        Self::Bold,
        Self::Italic,
        Self::BoldItalic,
        Self::Mono,
        Self::CjkRegular,
        Self::CjkBold,
        Self::Math,
    ];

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

    /// The bundled font's PostScript name.
    fn bundled_name(self) -> &'static str {
        match self {
            Self::Regular => "STIXTwoText-Regular",
            Self::Bold => "STIXTwoText-Bold",
            Self::Italic => "STIXTwoText-Italic",
            Self::BoldItalic => "STIXTwoText-BoldItalic",
            Self::Mono => "NotoSansMono-Regular",
            Self::CjkRegular => "NotoSerifCJKjp-Regular",
            Self::CjkBold => "NotoSerifCJKjp-Bold",
            Self::Math => "STIXTwoMath-Regular",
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
            Self::Math => "F8",
        }
    }

    /// The bundled font file.
    fn bundled(self) -> &'static [u8] {
        match self {
            Self::Regular => include_bytes!("../fonts/STIXTwoText-Regular.ttf"),
            Self::Bold => include_bytes!("../fonts/STIXTwoText-Bold.ttf"),
            Self::Italic => include_bytes!("../fonts/STIXTwoText-Italic.ttf"),
            Self::BoldItalic => include_bytes!("../fonts/STIXTwoText-BoldItalic.ttf"),
            Self::Mono => include_bytes!("../fonts/NotoSansMono-Regular.ttf"),
            Self::CjkRegular => include_bytes!("../fonts/NotoSerifCJKjp-Regular.otf"),
            Self::CjkBold => include_bytes!("../fonts/NotoSerifCJKjp-Bold.otf"),
            Self::Math => include_bytes!("../fonts/STIXTwoMath-Regular.ttf"),
        }
    }

    /// The font for the characters this one lacks.
    fn fallback(self) -> Option<Font> {
        match self {
            Self::Regular | Self::Italic | Self::Mono => Some(Self::CjkRegular),
            Self::Bold | Self::BoldItalic => Some(Self::CjkBold),
            Self::CjkRegular | Self::CjkBold | Self::Math => None,
        }
    }
}

/// A font file's bytes: bundled with rinpdf, or the document's own.
#[derive(Clone)]
enum Bytes {
    Bundled(&'static [u8]),
    Own(Arc<Vec<u8>>),
}

impl Bytes {
    fn get(&self) -> &[u8] {
        match self {
            Self::Bundled(b) => b,
            Self::Own(b) => b,
        }
    }
}

/// Why a document's own font can't set it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
    /// A face's file isn't a font rinpdf reads.
    Unreadable { family: String, style: &'static str },
    /// The document uses a face the family lacks.
    Missing { family: String, style: &'static str },
    /// The font's license doesn't allow embedding it, or only its bitmaps.
    NotEmbeddable { family: String },
    /// The font may only be embedded whole, which a face of a collection
    /// can't be.
    WholeCollection { family: String },
}

impl std::fmt::Display for FontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable { family, style } => write!(f, "The {style} face of the font “{family}” can't be read."),
            Self::Missing { family, style } => {
                write!(f, "The font “{family}” has no {style} face, which the document uses.")
            }
            Self::NotEmbeddable { family } => write!(f, "The font “{family}” doesn't allow embedding in a PDF."),
            Self::WholeCollection { family } => {
                write!(f, "The font “{family}” may only be embedded whole, which can't be done from a font collection.")
            }
        }
    }
}

impl std::error::Error for FontError {}

/// A face of a font file, read: the file, which of its faces (a collection
/// has several), and its PostScript name.
#[derive(Clone)]
struct Loaded {
    bytes: Bytes,
    index: u32,
    face: Face,
    name: String,
    /// Whether its license forbids subsetting it: then it is embedded
    /// whole, its glyphs numbered as in the font.
    whole: bool,
}

/// The faces a document is set in, one for each [`Font`]: the bundled
/// ones unless the document brings its own. Cloning it is cheap.
#[derive(Clone)]
pub struct Fonts {
    faces: Arc<[Loaded; 8]>,
    /// The text's family, if the document brings it, and which of its
    /// faces it lacks (bundled ones stand in, so long as nothing uses them).
    family: Option<(String, [bool; 4])>,
}

impl Default for Fonts {
    /// The bundled fonts.
    fn default() -> Self {
        static BUNDLED: OnceLock<Fonts> = OnceLock::new();
        BUNDLED
            .get_or_init(|| Fonts {
                family: None,
                faces: Arc::new(Font::ALL.map(|f| Loaded {
                    bytes: Bytes::Bundled(f.bundled()),
                    index: 0,
                    face: Face::new(f.bundled(), 0).expect("a bundled font"),
                    name: f.bundled_name().to_owned(),
                    whole: false,
                })),
            })
            .clone()
    }
}

impl Fonts {
    /// The bundled fonts, with `family` for the text.
    pub fn with_text(family: &Family) -> Result<Self, FontError> {
        let mut faces = (*Self::default().faces).clone();
        let mut missing = [false; 4];
        let files = [&family.regular, &family.bold, &family.italic, &family.bold_italic];
        for (i, file) in files.into_iter().enumerate() {
            let Some(file) = file else {
                missing[i] = true;
                continue;
            };
            let unreadable = || FontError::Unreadable { family: family.name.clone(), style: STYLES[i] };
            let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = file.data.clone();
            let face = Face::new(Blob::from(shared), file.index).ok_or_else(unreadable)?;
            // The license's embedding rights (OS/2 fsType): restricted, unless
            // print-and-preview or editable embedding is allowed too; or bitmaps
            // only, while rinpdf embeds outlines.
            let rights = face.tables().os2().map_or(0, |o| o.fs_type());
            if (rights & 0x2 != 0 && rights & 0xc == 0) || rights & 0x200 != 0 {
                return Err(FontError::NotEmbeddable { family: family.name.clone() });
            }
            let whole = rights & 0x100 != 0;
            if whole && file.data.starts_with(b"ttcf") {
                return Err(FontError::WholeCollection { family: family.name.clone() });
            }
            let name = postscript_name(&face).unwrap_or_else(|| format!("{}-{}", ascii(&family.name), STYLES[i]));
            faces[i] = Loaded { bytes: Bytes::Own(file.data.clone()), index: file.index, face, name, whole };
        }
        Ok(Self { faces: Arc::new(faces), family: Some((family.name.clone(), missing)) })
    }

    /// That `font`'s file can't be read: a face of the document's own
    /// family, or else the bundled font.
    fn unreadable(&self, font: Font) -> FontError {
        match (&self.family, &self.faces[font as usize].bytes) {
            (Some((family, _)), Bytes::Own(_)) => {
                FontError::Unreadable { family: family.clone(), style: STYLES[font as usize] }
            }
            _ => FontError::Unreadable { family: font.bundled_name().to_owned(), style: "regular" },
        }
    }

    /// Fails if the document uses a face of its own family that the family
    /// lacks.
    pub fn check(&self, used: &Used) -> Result<(), FontError> {
        let Some((family, missing)) = &self.family else { return Ok(()) };
        match used.fonts.keys().find(|&&f| (f as usize) < 4 && missing[f as usize]) {
            Some(&f) => Err(FontError::Missing { family: family.clone(), style: STYLES[f as usize] }),
            None => Ok(()),
        }
    }

    /// `text` in pieces, each with the font that sets it: this one, or its
    /// fallback for the characters this one lacks and the fallback has. A
    /// combining mark or a space goes with what comes before it.
    pub fn segments<'t>(&self, font: Font, text: &'t str) -> Vec<(&'t str, Font)> {
        let own = self.face(font).charmap();
        let fallback = font.fallback().map(|f| (f, self.face(f).charmap()));
        let mut out = Vec::new();
        let (mut start, mut current) = (0, None);
        for (i, c) in text.char_indices() {
            let font = match &fallback {
                _ if is_mark(c) || c.is_whitespace() => current.unwrap_or(font),
                Some((f, map)) if own.map_unicode(c).is_none() && map.map_unicode(c).is_some() => *f,
                _ => font,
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

    pub(crate) fn face(&self, font: Font) -> &Face {
        &self.faces[font as usize].face
    }

    /// Thousandths of the font size in each of the font's units.
    fn scale(&self, font: Font) -> f32 {
        1000.0 / f32::from(self.face(font).units_per_em())
    }

    /// The glyphs that set `text`, left to right.
    pub fn shape(&self, font: Font, text: &str) -> Shaped {
        self.shape_with(font, text, &[])
    }

    /// As [`Self::shape`], with OpenType `features` on.
    pub fn shape_with(&self, font: Font, text: &str, features: &[harfrust::Feature]) -> Shaped {
        let face = self.face(font);
        let mut buffer = Buffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        // A math font keeps its math features under the math script.
        if font == Font::Math {
            buffer.set_script(Some(harfrust::Script::MATH));
        }
        // Right-to-left scripts are not supported: text is set in the order
        // it is written.
        buffer.set_direction(Direction::LeftToRight);
        // It fails only on a buffer that is already shaped.
        let _ = harfrust::shape(&ShaperFont::new(face), &mut buffer, ShapeOptions::new().features(features));
        let scale = self.scale(font);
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
    pub fn width(&self, font: Font, text: &str, size: f32) -> f32 {
        self.shape(font, text).width(size)
    }

    /// The width the font gives `glyph`, in thousandths of the font size.
    pub fn advance(&self, font: Font, glyph: u16) -> f32 {
        self.face(font).glyph_metrics().h_advance(glyph.into()) * self.scale(font)
    }

    /// The font's space, which shows nothing but copies as a space.
    pub fn space(&self, font: Font) -> Glyph {
        let id = self.face(font).charmap().map_unicode(' ').map_or(0, |g| g.to_u32() as u16);
        Glyph { id, advance: self.advance(font, id), offset: (0.0, 0.0), text: " ".into() }
    }

    /// What the PDF says of the font, in thousandths of the font size.
    fn descriptor(&self, font: Font) -> Descriptor {
        let tables = self.face(font).tables();
        let scale = self.scale(font);
        let units = |v: i16| f32::from(v) * scale;
        let (head, hhea) = (tables.head().ok(), tables.hhea().ok());
        let bbox = head.map_or([0.0; 4], |h| [h.x_min(), h.y_min(), h.x_max(), h.y_max()].map(units));
        let cap_height = tables.os2().ok().and_then(|o| o.s_cap_height()).map_or(700.0, units);
        let italic_angle = tables.post().map_or(0.0, |p| p.italic_angle().to_f32());
        // Fixed-pitch or serif; symbolic (beyond Adobe's Latin set) or
        // not; italic.
        let mut flags = match font {
            Font::Mono => 32 | 1,
            Font::CjkRegular | Font::CjkBold | Font::Math => 4 | 2,
            _ => 32 | 2,
        };
        if font.is_italic() {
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

impl Family {
    /// The faces of the family called `name` (as its fonts name it, in any
    /// case) among `files`, those first preferred: for regular, bold,
    /// italic and bold italic, the face of the nearest weight, regular
    /// below 600 and bold above. `None` if no face is of the family.
    pub fn find(name: &str, files: impl IntoIterator<Item = Arc<Vec<u8>>>) -> Option<Family> {
        let wanted = words(name);
        let mut best: [Option<(u16, FaceFile)>; 4] = Default::default();
        for data in files {
            let count = match read_fonts::FileRef::new(&data) {
                Ok(read_fonts::FileRef::Collection(c)) => c.len(),
                Ok(read_fonts::FileRef::Font(_)) => 1,
                Err(_) => 0,
            };
            for index in 0..count {
                let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = data.clone();
                let Some(face) = Face::new(Blob::from(shared), index) else { continue };
                let names = face.names();
                let named = [NameId::TYPOGRAPHIC_FAMILY_NAME, NameId::FAMILY_NAME].into_iter().any(|id| {
                    names
                        .get(id)
                        .and_then(|n| n.english_or_first())
                        .is_some_and(|n| words(&n.name().to_string()) == wanted)
                });
                if !named {
                    continue;
                }
                let os2 = face.tables().os2().ok();
                let weight = os2.as_ref().map_or(400, |o| o.us_weight_class());
                // Italic or oblique by any of the ways a font says so, as some
                // forget one.
                let tables = face.tables();
                let italic = os2.as_ref().is_some_and(|o| o.fs_selection().bits() & 0x201 != 0)
                    || tables.head().is_ok_and(|h| h.mac_style().bits() & 0x2 != 0)
                    || tables.post().is_ok_and(|p| p.italic_angle().to_f32() != 0.0);
                let bold = weight >= 600;
                let slot = usize::from(bold) + 2 * usize::from(italic);
                let off = weight.abs_diff(if bold { 700 } else { 400 });
                if best[slot].as_ref().is_none_or(|(o, _)| off < *o) {
                    best[slot] = Some((off, FaceFile { data: data.clone(), index }));
                }
            }
        }
        if best.iter().all(Option::is_none) {
            return None;
        }
        let [regular, bold, italic, bold_italic] = best.map(|b| b.map(|(_, file)| file));
        Some(Family { name: name.to_owned(), regular, bold, italic, bold_italic })
    }
}

/// A name's words, lowercase: how family names are compared.
fn words(name: &str) -> Vec<String> {
    name.split_whitespace().map(str::to_lowercase).collect()
}

/// The text faces' styles, in [`Font`]'s order.
const STYLES: [&str; 4] = ["regular", "bold", "italic", "bold italic"];

/// The face's PostScript name, as a PDF names fonts: printable ASCII, no
/// spaces.
fn postscript_name(face: &Face) -> Option<String> {
    let name = face.names().get(NameId::POSTSCRIPT_NAME)?.english_or_first()?;
    let name = ascii(&name.name().to_string());
    (!name.is_empty()).then_some(name)
}

fn ascii(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_graphic() && !"[](){}<>/%#".contains(*c)).collect()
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
    /// The characters shown as the missing-glyph box, as first drawn.
    missing: Vec<char>,
}

#[derive(Debug, Default)]
struct UsedFont {
    glyphs: GlyphRemapper,
    /// The text each glyph shows, by its number in the subset.
    text: BTreeMap<u16, String>,
}

impl Used {
    /// The number `glyph` of `font` has in the PDF, remembering it and the
    /// text it shows: its number in the subset, or in the font if `fonts`
    /// embeds it whole. The missing-glyph box stands for any character, so
    /// it shows U+FFFD, the replacement character.
    pub fn code(&mut self, fonts: &Fonts, font: Font, glyph: &Glyph) -> u16 {
        let subset = self.fonts.entry(font).or_default().glyphs.remap(glyph.id);
        let code = if fonts.faces[font as usize].whole { glyph.id } else { subset };
        if glyph.id == 0 {
            for c in glyph.text.chars() {
                if !self.missing.contains(&c) {
                    self.missing.push(c);
                }
            }
        }
        let used = self.fonts.entry(font).or_default();
        if code == 0 {
            used.text.insert(0, "\u{fffd}".into());
        } else if !glyph.text.is_empty() {
            used.text.entry(code).or_insert_with(|| glyph.text.clone());
        }
        code
    }

    /// The characters no font has, shown as the missing-glyph box, in the
    /// order they were first drawn.
    pub fn missing(&self) -> &[char] {
        &self.missing
    }

    /// The fonts to embed: each one's glyphs that the document uses. Fails
    /// if a face of the document's own family doesn't subset: its file is
    /// malformed past what reading it checked.
    pub fn files(&self, fonts: &Fonts) -> Result<Vec<FontFile>, FontError> {
        self.fonts
            .iter()
            .map(|(&font, used)| {
                let loaded = &fonts.faces[font as usize];
                let originals: Vec<u16> = used.glyphs.remapped_gids().collect();
                let (data, name, widths) = if loaded.whole {
                    let mut glyphs = originals;
                    glyphs.sort_unstable();
                    let widths = glyphs.iter().map(|&g| (g, fonts.advance(font, g))).collect();
                    (loaded.bytes.get().to_vec(), loaded.name.clone(), widths)
                } else {
                    let data = subsetter::subset(loaded.bytes.get(), loaded.index, &used.glyphs)
                        .map_err(|_| fonts.unreadable(font))?;
                    let widths = (0..).zip(&originals).map(|(code, &g)| (code, fonts.advance(font, g))).collect();
                    (data, format!("{}+{}", tag(&originals), loaded.name), widths)
                };
                Ok(FontFile {
                    resource: font.resource(),
                    name,
                    descriptor: fonts.descriptor(font),
                    widths,
                    text: used.text.iter().map(|(&code, text)| (code, text.clone())).collect(),
                    cff: data.starts_with(b"OTTO"),
                    data,
                })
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
            let shaped = Fonts::default().shape(f, "Aa");
            assert!(shaped.glyphs.iter().all(|g| g.id != 0), "{f:?}");
            for g in &shaped.glyphs {
                used.code(&Fonts::default(), f, g);
            }
        }
        let files = used.files(&Fonts::default()).unwrap();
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
        assert_eq!(Fonts::default().width(Font::Mono, "Hi", 10.0), 12.0);
        assert!(Fonts::default().width(Font::Bold, "Hi", 10.0) > Fonts::default().width(Font::Regular, "Hi", 10.0));
        // Kerning brings A and V closer than their own widths.
        let av = Fonts::default().shape(Font::Regular, "AV");
        assert!(av.glyphs[0].advance < Fonts::default().advance(Font::Regular, av.glyphs[0].id));
    }

    #[test]
    fn sets_vietnamese_greek_and_cyrillic() {
        for text in ["Tiếng Việt: ơ ư ă đ", "Ελληνικά", "Кириллица"] {
            for f in Font::ALL {
                assert!(Fonts::default().shape(f, text).glyphs.iter().all(|g| g.id != 0), "{f:?} {text}");
            }
        }
    }

    #[test]
    fn cjk_comes_from_the_fallback() {
        assert_eq!(
            Fonts::default().segments(Font::Regular, "日本語 and 中文、한국어"),
            [("日本語 ", Font::CjkRegular), ("and ", Font::Regular), ("中文、한국어", Font::CjkRegular)]
        );
        assert_eq!(
            Fonts::default().segments(Font::BoldItalic, "x漢"),
            [("x", Font::BoldItalic), ("漢", Font::CjkBold)]
        );
        assert_eq!(
            Fonts::default().segments(Font::Mono, "a = \"字\""),
            [("a = \"", Font::Mono), ("字", Font::CjkRegular), ("\"", Font::Mono)]
        );
        assert_eq!(
            Fonts::default().segments(Font::Regular, "e\u{301}"),
            [("e\u{301}", Font::Regular)],
            "a mark stays with its letter"
        );
        for text in ["日本語のかなカナ", "中文简体字", "한국어"] {
            assert!(Fonts::default().shape(Font::CjkRegular, text).glyphs.iter().all(|g| g.id != 0), "{text}");
        }
    }

    #[test]
    fn a_missing_character_is_the_box_and_keeps_its_text() {
        // Neither font has a private-use character.
        assert_eq!(Fonts::default().segments(Font::Regular, "a\u{f8ff}b"), [("a\u{f8ff}b", Font::Regular)]);
        let glyphs = Fonts::default().shape(Font::Regular, "a漢b").glyphs;
        assert_eq!(glyphs[1].id, 0);
        let texts: Vec<&str> = glyphs.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(texts, ["a", "漢", "b"]);
    }

    #[test]
    fn a_cluster_of_glyphs_shows_its_text_once() {
        // e and a combining circumflex and acute: one character's worth of
        // text, however many glyphs set it.
        let glyphs = Fonts::default().shape(Font::Regular, "e\u{302}\u{301}x").glyphs;
        let texts: String = glyphs.iter().map(|g| g.text.as_str()).collect();
        assert_eq!(texts, "e\u{302}\u{301}x");
        assert!(glyphs.iter().all(|g| g.id != 0));
    }

    #[test]
    fn the_box_shows_the_replacement_character() {
        let mut used = Used::default();
        for g in &Fonts::default().shape(Font::Regular, "漢字").glyphs {
            assert_eq!(used.code(&Fonts::default(), Font::Regular, g), 0);
        }
        assert_eq!(used.files(&Fonts::default()).unwrap()[0].text, [(0, "\u{fffd}".to_owned())]);
        assert_eq!(used.missing(), ['漢', '字']);
    }

    #[test]
    fn numbers_glyphs_for_the_subset_from_zero() {
        let mut used = Used::default();
        let shaped = Fonts::default().shape(Font::Regular, "abba");
        let codes: Vec<u16> = shaped.glyphs.iter().map(|g| used.code(&Fonts::default(), Font::Regular, g)).collect();
        assert_eq!(codes, [1, 2, 2, 1], "0 is the missing-glyph box");
        let files = used.files(&Fonts::default()).unwrap();
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert!(file.name.ends_with("+STIXTwoText-Regular"));
        assert_eq!(file.name.find('+'), Some(6));
        assert_eq!(file.widths.len(), 3);
        assert_eq!(file.text, [(1, "a".to_owned()), (2, "b".to_owned())]);
        assert!(file.data.len() < Font::Regular.bundled().len() / 10, "{} bytes", file.data.len());
    }

    /// Noto Sans Mono with embedding rights `rights`, as a family.
    fn with_rights(rights: u16) -> Family {
        let mut data = Font::Mono.bundled().to_vec();
        let tables = usize::from(u16::from_be_bytes([data[4], data[5]]));
        let record = (0..tables).map(|i| 12 + 16 * i).find(|&r| &data[r..r + 4] == b"OS/2").unwrap();
        let os2 = u32::from_be_bytes(data[record + 8..record + 12].try_into().unwrap()) as usize;
        data[os2 + 8..os2 + 10].copy_from_slice(&rights.to_be_bytes());
        let regular = Some(crate::doc::FaceFile { data: Arc::new(data), index: 0 });
        Family { name: "Mono".into(), regular, ..Family::default() }
    }

    #[test]
    fn follows_the_licenses_embedding_rights() {
        let refused = |rights| matches!(Fonts::with_text(&with_rights(rights)), Err(FontError::NotEmbeddable { .. }));
        assert!(refused(0x2), "restricted");
        assert!(refused(0x200), "bitmaps only");
        assert!(!refused(0x2 | 0x4), "restricted, but print and preview");
        assert!(!refused(0x8), "editable");
        assert!(!refused(0));
    }

    #[test]
    fn a_font_that_may_not_be_subset_is_embedded_whole() {
        let family = with_rights(0x100);
        let fonts = Fonts::with_text(&family).unwrap();
        let mut used = Used::default();
        let glyphs = fonts.shape(Font::Regular, "ba").glyphs;
        let codes: Vec<u16> = glyphs.iter().map(|g| used.code(&fonts, Font::Regular, g)).collect();
        assert_eq!(codes, glyphs.iter().map(|g| g.id).collect::<Vec<_>>(), "numbered as in the font");
        let file = &used.files(&fonts).unwrap()[0];
        assert_eq!(file.data, **family.regular.as_ref().unwrap().data);
        assert_eq!(file.name, "NotoSansMono-Regular", "no subset tag");
        // With .notdef, which every font has.
        let mut sorted = [vec![0], codes].concat();
        sorted.sort();
        assert_eq!(file.widths.iter().map(|w| w.0).collect::<Vec<_>>(), sorted);
    }

    #[test]
    fn finds_a_familys_faces_by_its_name() {
        let stix = [Font::Regular, Font::Bold, Font::Italic, Font::BoldItalic, Font::Mono];
        let files: Vec<Arc<Vec<u8>>> = stix.iter().map(|f| Arc::new(f.bundled().to_vec())).collect();
        let family = Family::find("stix two  TEXT", files.clone()).unwrap();
        let faces = [&family.regular, &family.bold, &family.italic, &family.bold_italic];
        for (face, file) in faces.into_iter().zip(&files) {
            assert_eq!(face.as_ref().map(|f| &f.data), Some(file));
        }
        let mono = Family::find("Noto Sans Mono", files.clone()).unwrap();
        assert!(mono.regular.is_some() && mono.bold.is_none() && mono.italic.is_none());
        assert_eq!(Family::find("Garamond", files), None);
        assert_eq!(Family::find("Noto Sans Mono", [Arc::new(b"junk".to_vec())]), None);
    }

    #[test]
    fn a_face_is_italic_by_any_sign_of_it() {
        // STIX Two Text Italic, its OS/2 italic bit cleared, as some fonts
        // have it: its slant still tells.
        let mut data = Font::Italic.bundled().to_vec();
        let tables = usize::from(u16::from_be_bytes([data[4], data[5]]));
        let record = (0..tables).map(|i| 12 + 16 * i).find(|&r| &data[r..r + 4] == b"OS/2").unwrap();
        let os2 = u32::from_be_bytes(data[record + 8..record + 12].try_into().unwrap()) as usize;
        data[os2 + 63] &= !1;
        let family = Family::find("STIX Two Text", [Arc::new(data)]).unwrap();
        assert!(family.italic.is_some() && family.regular.is_none());
    }
}
