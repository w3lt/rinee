//! Compiles rinee documents to PDF with the Typst compiler.
//!
//! [`Compiler`] holds the loaded fonts and the Typst standard library, both
//! expensive to build, so create it once and reuse it for every export.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use typst::diag::{FileError, FileResult, Severity, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World, WorldExt};
use typst_kit::fonts::FontStore;
use typst_layout::PagedDocument;
use typst_pdf::PdfOptions;

mod cite;
mod math;

pub use cite::{Citations, format_citations};

pub use math::MathSvg;

/// A problem reported by Typst, with the generated-source range it concerns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub error: bool,
    pub message: String,
    pub hints: Vec<String>,
    /// The line of the Markdown document it concerns, when known.
    pub line: Option<usize>,
    /// The generated Typst it points at.
    pub snippet: Option<String>,
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(line) = self.line {
            write!(f, "line {line}: ")?;
        }
        write!(f, "{}: {}", if self.error { "error" } else { "warning" }, self.message)?;
        for h in &self.hints {
            write!(f, "\n  hint: {h}")?;
        }
        Ok(())
    }
}

/// The result of a successful export.
pub struct Pdf {
    pub bytes: Vec<u8>,
    pub warnings: Vec<Diagnostic>,
}

pub struct Compiler {
    library: LazyHash<Library>,
    fonts: FontStore,
}

impl Compiler {
    /// A compiler using the fonts bundled with Typst plus the system fonts.
    pub fn new() -> Self {
        let mut fonts = FontStore::new();
        fonts.extend(typst_kit::fonts::embedded());
        fonts.extend(typst_kit::fonts::system());
        Self::with_fonts(fonts)
    }

    /// A compiler using only the fonts bundled with Typst: fast to create
    /// and identical on every machine.
    pub fn embedded_fonts_only() -> Self {
        let mut fonts = FontStore::new();
        fonts.extend(typst_kit::fonts::embedded());
        Self::with_fonts(fonts)
    }

    fn with_fonts(fonts: FontStore) -> Self {
        // HTML too, for formulas as MathML.
        let library = Library::builder().with_features([typst::Feature::Html].into_iter().collect()).build();
        Self { library: LazyHash::new(library), fonts }
    }

    /// Compiles rinee Markdown to PDF. Relative image paths resolve against
    /// `root`, normally the folder holding the document; files outside it
    /// cannot be read.
    pub fn markdown_to_pdf(&self, markdown: &str, root: &Path) -> Result<Pdf, Vec<Diagnostic>> {
        self.export(markdown, root, |source| self.typst_to_pdf(source, root))
    }

    /// rinee Markdown as one tall PNG image (in `Pdf::bytes`): the PDF's
    /// layout without page ends, at twice its size for sharpness; a page
    /// break starts a new stretch below the last.
    pub fn markdown_to_png(&self, markdown: &str, root: &Path) -> Result<Pdf, Vec<Diagnostic>> {
        self.export(markdown, root, |source| {
            // After the template's page settings, which it overrides.
            let tall = "#set page(height: auto, numbering: none)\n";
            let source = match source.find("#set page(").and_then(|p| source[p..].find('\n').map(|n| p + n + 1)) {
                Some(at) => format!("{}{tall}{}", &source[..at], &source[at..]),
                None => format!("{tall}{source}"),
            };
            let world = self.world(&source, root);
            let warned = typst::compile::<PagedDocument>(&world);
            let warnings = convert(&world, &warned.warnings);
            let document = warned.output.map_err(|errs| convert(&world, errs.as_slice()))?;
            let white = Some(typst::visualize::Color::WHITE);
            let pixmap = typst_render::render_merged(
                &document,
                &typst_render::RenderOptions::default(),
                typst::layout::Abs::zero(),
                white,
            );
            let bytes = pixmap.encode_png().map_err(|e| {
                vec![Diagnostic { error: true, message: e.to_string(), hints: Vec::new(), line: None, snippet: None }]
            })?;
            Ok(Pdf { bytes, warnings })
        })
    }

    /// Exports rinee Markdown through `finish`, which takes its Typst
    /// source: images Typst can't read get placeholders and warnings, and
    /// every message points into the Markdown.
    fn export(
        &self,
        markdown: &str,
        root: &Path,
        finish: impl FnOnce(&str) -> Result<Pdf, Vec<Diagnostic>>,
    ) -> Result<Pdf, Vec<Diagnostic>> {
        let markdown = normalize_newlines(markdown);
        let doc = rinee_core::parse(&markdown);
        let locate = |mut d: Diagnostic| {
            locate_in_markdown(&mut d, &markdown);
            d
        };
        // An image Typst can't read would fail the whole export: it gets a
        // placeholder, and a warning saying why.
        let problems = std::cell::RefCell::new(Vec::<(String, &str)>::new());
        let image_ok = |url: &str| {
            let Some(why) = image_problem(url, root) else { return true };
            let mut problems = problems.borrow_mut();
            if !problems.iter().any(|(u, _)| u == url) {
                problems.push((url.to_owned(), why));
            }
            false
        };
        let source = rinee_core::to_typst_with(&doc, &image_ok);
        let missing = problems.into_inner().into_iter().map(|(url, why)| Diagnostic {
            error: false,
            message: format!("image {url} {why}; a placeholder stands in"),
            hints: Vec::new(),
            line: None,
            snippet: Some(url),
        });
        match finish(&source) {
            Ok(pdf) => Ok(Pdf { warnings: missing.chain(pdf.warnings).map(locate).collect(), ..pdf }),
            Err(errors) => Err(errors.into_iter().map(locate).collect()),
        }
    }

    /// rinee Markdown as a Word file, its formulas as Word equations laid
    /// out by Typst (any it can't lay out stay as their source) and its
    /// PNG, JPEG and GIF images embedded. Image paths resolve against
    /// `root` as for the PDF.
    pub fn markdown_to_docx(&self, markdown: &str, root: &Path) -> Vec<u8> {
        let markdown = normalize_newlines(markdown);
        rinee_core::docx::to_docx_with(&rinee_core::parse(&markdown), &DocxParts { compiler: self, root })
    }

    /// Compiles Typst source to PDF.
    pub fn typst_to_pdf(&self, source: &str, root: &Path) -> Result<Pdf, Vec<Diagnostic>> {
        let world = self.world(source, root);
        let warned = typst::compile::<PagedDocument>(&world);
        let warnings = convert(&world, &warned.warnings);
        let document = warned.output.map_err(|errs| convert(&world, errs.as_slice()))?;
        let bytes =
            typst_pdf::pdf(&document, &PdfOptions::default()).map_err(|errs| convert(&world, errs.as_slice()))?;
        Ok(Pdf { bytes, warnings })
    }

    /// Compiles Typst source to laid-out pages.
    fn compile_paged(&self, source: &str, root: &Path) -> Result<PagedDocument, Vec<Diagnostic>> {
        let world = self.world(source, root);
        typst::compile::<PagedDocument>(&world).output.map_err(|errs| convert(&world, errs.as_slice()))
    }

    fn world(&self, source: &str, root: &Path) -> DocWorld<'_> {
        let main = RootedPath::new(VirtualRoot::Project, VirtualPath::new("/__rinee_main.typ").unwrap()).intern();
        DocWorld { compiler: self, main: Source::new(main, source.to_owned()), root: root.to_path_buf() }
    }
}

/// What a Word file takes from outside the document.
struct DocxParts<'a> {
    compiler: &'a Compiler,
    root: &'a Path,
}

impl rinee_core::docx::DocxResources for DocxParts<'_> {
    fn equation(&self, math: &str, display: bool) -> Option<String> {
        let mathml = self.compiler.math_mathml(math, display).ok()?;
        rinee_core::omml::from_mathml(&mathml)
    }

    fn image(&self, url: &str) -> Option<rinee_core::docx::DocxImage> {
        use typst::visualize::{ExchangeFormat, RasterImage};
        if url.contains("://") {
            return None;
        }
        // As Typst finds it for the PDF: inside the document's folder.
        let path = VirtualPath::new(format!("/{url}")).ok()?.realize(self.root).ok()?;
        let data = std::fs::read(path).ok()?;
        let detected = ExchangeFormat::detect(&data)?;
        let format = match detected {
            ExchangeFormat::Png => "png",
            ExchangeFormat::Jpg => "jpeg",
            ExchangeFormat::Gif => "gif",
            // Word reads WebP only in its newest versions.
            _ => return None,
        };
        let image = RasterImage::plain(Bytes::new(data.clone()), detected).ok()?;
        Some(rinee_core::docx::DocxImage { bytes: data, format, width: image.width(), height: image.height() })
    }

    fn diagram(&self, code: &str) -> Option<rinee_core::docx::DocxImage> {
        self.diagram_png(code)
    }
}

impl DocxParts<'_> {
    /// Diagram `code` as a PNG, drawn by Typst at twice its size for
    /// sharpness and shown at its own.
    fn diagram_png(&self, code: &str) -> Option<rinee_core::docx::DocxImage> {
        let svg = rinee_core::diagram::svg(code).ok()?;
        let literal = svg.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        let source = format!("#set page(width: auto, height: auto, margin: 0pt)\n#image(bytes(\"{literal}\"))\n");
        let doc = self.compiler.compile_paged(&source, self.root).ok()?;
        let page = doc.pages().first()?;
        let size = page.frame.size();
        let png = typst_render::render(page, &typst_render::RenderOptions::default()).encode_png().ok()?;
        let px = |pt: f64| (pt * 96.0 / 72.0).round() as u32;
        Some(rinee_core::docx::DocxImage {
            bytes: png,
            format: "png",
            width: px(size.x.to_pt()),
            height: px(size.y.to_pt()),
        })
    }
}

/// Why Typst can't read the image the document calls `url`, if it can't:
/// it reads files inside `root` that hold a picture, not web addresses.
fn image_problem(url: &str, root: &Path) -> Option<&'static str> {
    if url.contains("://") {
        return Some("is on the web, which the PDF doesn't download");
    }
    let not_found = Some("was not found next to the document");
    let Some(path) = VirtualPath::new(format!("/{url}")).ok().and_then(|p| p.realize(root).ok()) else {
        return not_found;
    };
    let Ok(data) = std::fs::read(&path) else { return not_found };
    let vector = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "svg" | "svgz" | "pdf"));
    (!vector && typst::visualize::ExchangeFormat::detect(&data).is_none()).then_some("is not a picture")
}

impl Default for Compiler {
    fn default() -> Self {
        Self::new()
    }
}

/// Finds where in the Markdown a diagnostic's snippet came from, and adds
/// a hint when it looks like LaTeX math, which Typst reads differently.
fn locate_in_markdown(d: &mut Diagnostic, markdown: &str) {
    let Some(snippet) = d.snippet.as_deref().map(str::trim).filter(|s| !s.is_empty()) else { return };
    // Generated strings are quoted; the Markdown has them bare.
    let bare = snippet.trim_matches('"');
    // Only where the text is unambiguous: a wrong line is worse than none.
    let unique = |s: &str| (markdown.matches(s).count() == 1).then(|| markdown.find(s)).flatten();
    let Some(at) = unique(snippet).or_else(|| unique(bare)) else { return };
    d.line = Some(markdown[..at].matches('\n').count() + 1);
    // `\alpha` is an escaped `a` followed by `lpha` in Typst math.
    if at > 1
        && markdown[..at - 1].ends_with('\\')
        && let Some(hint) = latex_hint(&markdown[at - 2..])
    {
        d.hints.insert(0, hint);
    }
}

/// For math holding a LaTeX command such as `\alpha`, how Typst writes it.
pub(crate) fn latex_hint(math: &str) -> Option<String> {
    let start = math.find('\\')?;
    let word: String = math[start + 1..].chars().take_while(char::is_ascii_alphabetic).collect();
    (word.len() > 1).then(|| {
        format!("`\\{word}` is LaTeX; Typst math writes `{word}`. Format › Convert LaTeX Math rewrites the formula.")
    })
}

/// The Typst source the PDF of rinee Markdown is made from (without the
/// placeholders the PDF puts in for images it can't read).
pub fn markdown_to_typst(markdown: &str) -> String {
    rinee_core::to_typst(&rinee_core::parse(&normalize_newlines(markdown)))
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn convert(world: &DocWorld, diags: &[SourceDiagnostic]) -> Vec<Diagnostic> {
    diags
        .iter()
        .map(|d| {
            let mut message = d.message.to_string();
            let snippet = world.range(d.span).and_then(|r| world.main.text().get(r)).map(str::to_owned);
            if let Some(snippet) = &snippet {
                let short: String = snippet.chars().take(80).collect();
                message.push_str(&format!(" (in `{short}`)"));
            }
            Diagnostic {
                error: d.severity == Severity::Error,
                message,
                hints: d.hints.iter().map(|h| h.v.to_string()).collect(),
                line: None,
                snippet,
            }
        })
        .collect()
}

struct DocWorld<'a> {
    compiler: &'a Compiler,
    main: Source,
    root: PathBuf,
}

impl DocWorld<'_> {
    fn path(&self, id: FileId) -> FileResult<PathBuf> {
        match id.root() {
            VirtualRoot::Project => id.vpath().realize(&self.root).map_err(FileError::Realize),
            VirtualRoot::Package(_) => Err(FileError::Other(Some("packages are not available".into()))),
        }
    }
}

impl World for DocWorld<'_> {
    fn library(&self) -> &LazyHash<Library> {
        &self.compiler.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.compiler.fonts.book()
    }

    fn main(&self) -> FileId {
        self.main.id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == self.main.id() {
            return Ok(self.main.clone());
        }
        let bytes = self.file(id)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| FileError::InvalidUtf8)?;
        Ok(Source::new(id, text.to_owned()))
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        let path = self.path(id)?;
        let data = std::fs::read(&path).map_err(|e| FileError::from_io(e, &path))?;
        Ok(Bytes::new(data))
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.compiler.fonts.font(index)
    }

    fn today(&self, offset: Option<Duration>) -> Option<Datetime> {
        let secs = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        let offset_secs = offset.map_or(0, |d| d.seconds() as i64);
        let days = (secs + offset_secs).div_euclid(86_400);
        let (y, m, d) = civil_from_days(days);
        Datetime::from_ymd(y, m, d)
    }
}

/// Converts days since 1970-01-01 to a (year, month, day) civil date.
fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let y = (yoe + era * 400 + i64::from(m <= 2)) as i32;
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;

    static COMPILER: LazyLock<Compiler> = LazyLock::new(Compiler::embedded_fonts_only);

    /// The text laid out in `frame`, one string per run.
    fn texts(frame: &typst::layout::Frame, out: &mut Vec<String>) {
        for (_, item) in frame.items() {
            match item {
                typst::layout::FrameItem::Text(t) => out.push(t.text.to_string()),
                typst::layout::FrameItem::Group(g) => texts(&g.frame, out),
                _ => {}
            }
        }
    }

    /// The main part of a .docx, which is stored uncompressed.
    fn docx_document(docx: &[u8]) -> String {
        let text = String::from_utf8_lossy(docx);
        let start = text.find("<w:document").unwrap();
        let end = text.find("</w:document>").unwrap();
        text[start..end].to_owned()
    }

    #[test]
    fn missing_images_still_export() {
        let dir = std::env::temp_dir().join(format!("rinee-missing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("here.png"), png(4, 3)).unwrap();
        std::fs::write(dir.join("notes.txt"), "not an image").unwrap();
        let md = "# R\n\n![Chart](gone.png){#fig-c}\n\n![a](here.png) ![b](notes.txt) ![c](https://x.org/c.png) ![d](../out.png)\n";
        let pdf = COMPILER.markdown_to_pdf(md, &dir).unwrap_or_else(|e| panic!("{e:?}"));
        let warnings: Vec<String> = pdf.warnings.iter().map(ToString::to_string).collect();
        assert_eq!(
            warnings,
            [
                "line 3: warning: image gone.png was not found next to the document; a placeholder stands in",
                "line 5: warning: image notes.txt is not a picture; a placeholder stands in",
                "line 5: warning: image https://x.org/c.png is on the web, which the PDF doesn't download; a placeholder stands in",
                "line 5: warning: image ../out.png was not found next to the document; a placeholder stands in",
            ]
        );
        // Still a figure, as the editor numbers it.
        let source = rinee_core::to_typst_with(&rinee_core::parse(md), &|url| url == "here.png");
        let paged = COMPILER.compile_paged(&source, &dir).unwrap();
        let mut runs = Vec::new();
        texts(&paged.pages()[0].frame, &mut runs);
        assert!(runs.join(" ").replace('\u{a0}', " ").contains("Figure 1: Chart"), "{runs:?}");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn one_tall_image() {
        let md = "# Long\n\n".to_owned() + &"A paragraph of text.\n\n".repeat(80) + "\\newpage\n\nAfter\n";
        let png = COMPILER.markdown_to_png(&md, Path::new("/")).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(png.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let (w, h) = (
            u32::from_be_bytes(png.bytes[16..20].try_into().unwrap()),
            u32::from_be_bytes(png.bytes[20..24].try_into().unwrap()),
        );
        // A4's width at twice its size, and taller than two of its pages.
        assert_eq!(w, (595.28_f64 * 2.0).round() as u32);
        assert!(h > 2 * 1684, "{h}");
        let missing = COMPILER.markdown_to_png("![x](gone.png)\n", Path::new("/")).unwrap();
        assert_eq!(missing.warnings.len(), 1);
    }

    #[test]
    fn word_draws_diagrams() {
        let md = "```mermaid\nflowchart LR\n  A --> B\n```\n\n```mermaid\nnot one\n```\n";
        let docx = COMPILER.markdown_to_docx(md, Path::new("/"));
        let d = docx_document(&docx);
        assert_eq!(d.matches("<w:drawing>").count(), 1, "{d}");
        assert!(d.contains("descr=\"Diagram\"") && d.contains(">not one<"), "{d}");
        // A PNG of the diagram, sized as drawn (wider than tall).
        assert!(docx.windows(8).any(|w| w == b"\x89PNG\r\n\x1a\n"));
        let cx: i64 = d.split("<wp:extent cx=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
        let cy: i64 = d.split("cy=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
        assert!(cx > 2 * cy && cy > 0, "{cx} {cy}");
    }

    #[test]
    fn page_breaks_compile_anywhere() {
        // Typst allows no page break inside a container: there it is dropped.
        let md = "Cover\n\n\\newpage\n\n> \\newpage\n\n- \\newpage\n\n::: note\n\\newpage\n:::\n\nEnd[^n]\n\n[^n]: A\n\n    \\newpage\n";
        COMPILER.markdown_to_pdf(md, Path::new("/")).unwrap_or_else(|e| panic!("{e:?}"));
        let paged = COMPILER.compile_paged(&rinee_core::to_typst(&rinee_core::parse(md)), Path::new("/")).unwrap();
        assert_eq!(paged.pages().len(), 2);
    }

    #[test]
    fn word_export_writes_equations() {
        let md = "Area $pi r^2$, and $frac(a$.\r\n\r\n$$ sum_(i=1)^n i $$\n";
        let d = docx_document(&COMPILER.markdown_to_docx(md, Path::new("/")));
        assert!(d.contains("<m:oMath><m:r><w:rPr>"), "{d}");
        assert!(d.contains("<m:t xml:space=\"preserve\">π</m:t></m:r><m:sSup>"), "{d}");
        assert!(d.contains("<m:oMathPara><m:oMath><m:nary><m:naryPr><m:chr m:val=\"∑\"/>"), "{d}");
        // A formula Typst can't read stays as written.
        assert!(d.contains("<w:rStyle w:val=\"MathChar\"/></w:rPr><w:t xml:space=\"preserve\">frac(a</w:t>"), "{d}");
    }

    #[test]
    fn word_export_embeds_images_from_the_document_folder() {
        let base = std::env::temp_dir().join(format!("rinee-docx-img-{}", std::process::id()));
        let root = base.join("doc");
        std::fs::create_dir_all(root.join("img")).unwrap();
        // A 3×2 PNG; one outside the folder; formats Word can't take.
        let png = png(3, 2);
        std::fs::write(root.join("img/a.png"), &png).unwrap();
        std::fs::write(base.join("outside.png"), &png).unwrap();
        std::fs::write(root.join("b.svg"), "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"1\" height=\"1\"/>")
            .unwrap();
        let md = "![Chart](img/a.png)\n\n![Out](../outside.png)\n\n![Vector](b.svg)\n\n![Web](https://x.org/a.png)\n";
        let docx = COMPILER.markdown_to_docx(md, &root);
        let d = docx_document(&docx);
        assert_eq!(d.matches("<w:drawing>").count(), 1, "{d}");
        assert!(d.contains(&format!("<wp:extent cx=\"{}\" cy=\"{}\"/>", 3 * 9525, 2 * 9525)), "{d}");
        for alt in ["Out", "Vector", "Web"] {
            assert!(d.contains(&format!("<w:t xml:space=\"preserve\">{alt}</w:t>")), "{alt}: {d}");
        }
        assert!(docx.windows(png.len()).any(|w| w == png.as_slice()));
        std::fs::remove_dir_all(base).ok();
    }

    /// A blank RGB PNG of the given size.
    fn png(w: u32, h: u32) -> Vec<u8> {
        fn chunk(out: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = out.len();
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let crc = crc32(&out[start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        }
        fn crc32(data: &[u8]) -> u32 {
            let mut c = !0u32;
            for &b in data {
                c ^= u32::from(b);
                for _ in 0..8 {
                    c = if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
                }
            }
            !c
        }
        fn adler(data: &[u8]) -> u32 {
            let (mut a, mut b) = (1u32, 0u32);
            for &x in data {
                a = (a + u32::from(x)) % 65521;
                b = (b + a) % 65521;
            }
            (b << 16) | a
        }
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(&mut out, b"IHDR", &ihdr);
        // Each row: filter 0, then RGB pixels; stored in one uncompressed deflate block.
        let raw: Vec<u8> =
            (0..h).flat_map(|_| std::iter::once(0).chain(std::iter::repeat_n(255, 3 * w as usize))).collect();
        let mut z = vec![0x78, 0x01, 1];
        z.extend_from_slice(&(raw.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(raw.len() as u16)).to_le_bytes());
        z.extend_from_slice(&raw);
        z.extend_from_slice(&adler(&raw).to_be_bytes());
        chunk(&mut out, b"IDAT", &z);
        chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn every_formula_in_the_guide_becomes_an_equation() {
        let d = docx_document(&COMPILER.markdown_to_docx(rinee_core::GUIDE, Path::new("/")));
        assert!(d.matches("<m:oMath>").count() >= 5, "{d}");
        assert!(!d.contains("MathChar"), "{d}");
    }

    #[test]
    fn references_read_as_the_editor_shows_them() {
        let root = std::env::temp_dir().join(format!("rinee-refs-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("dot.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#)
            .unwrap();
        for lang in ["en", "de"] {
            let md = format!(
                "---\nlang: {lang}\n---\n# Intro {{#sec-i}}\n\n| a |\n|---|\n| 1 |\n: T {{#tbl-t}}\n\n\
                 $$ x = 1 $$ {{#eq-x}}\n\n::: theorem {{#thm-t}}\nTrue.\n:::\n\n![Dot](dot.svg){{#fig-d}}\n\n\
                 See @sec-i, @tbl-t, @eq-x, @thm-t, @fig-d.\n"
            );
            let doc = rinee_core::parse(&md);
            let paged = COMPILER
                .compile_paged(&rinee_core::to_typst(&doc), &root)
                .unwrap_or_else(|e| panic!("{}", e.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")));
            let mut runs = Vec::new();
            for page in paged.pages() {
                texts(&page.frame, &mut runs);
            }
            let text = runs.join(" ").replace('\u{a0}', " ");
            let targets = rinee_core::refs::targets(&doc);
            for label in ["sec-i", "tbl-t", "eq-x", "thm-t", "fig-d"] {
                let want = &targets[label].text;
                assert!(text.contains(want.as_str()), "{lang}: PDF lacks {want:?} in {text:?}");
            }
        }
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn citations_come_from_the_bibliography_file() {
        let root = std::env::temp_dir().join(format!("rinee-bib-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("refs.bib"),
            "@book{knuth:84, title = {The TeXbook}, author = {Knuth, Donald}, year = {1984}, publisher = {Addison-Wesley}}",
        )
        .unwrap();
        let md = "---\nbibliography: refs.bib\n---\n# Intro {#sec-i}\n\nAs @knuth:84 shows in @sec-i.\n";
        let paged = COMPILER
            .compile_paged(&rinee_core::to_typst(&rinee_core::parse(md)), &root)
            .unwrap_or_else(|e| panic!("{}", e.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")));
        let mut runs = Vec::new();
        for page in paged.pages() {
            texts(&page.frame, &mut runs);
        }
        let text = runs.join(" ").replace('\u{a0}', " ");
        for want in ["[1]", "Bibliography", "The TeXbook", "Section 1"] {
            assert!(text.contains(want), "PDF lacks {want:?} in {text:?}");
        }
        // Another style cites by author and year.
        let md = "---\nbibliography: refs.bib\ncitation-style: apa\n---\nAs @knuth:84 shows.\n";
        let paged = COMPILER
            .compile_paged(&rinee_core::to_typst(&rinee_core::parse(md)), &root)
            .unwrap_or_else(|e| panic!("{}", e.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")));
        let mut runs = Vec::new();
        for page in paged.pages() {
            texts(&page.frame, &mut runs);
        }
        let text = runs.join(" ");
        assert!(text.contains("Knuth") && text.contains("1984") && !text.contains("[1]"), "{text:?}");
        // A misspelt style is reported, not ignored.
        let md = "---\nbibliography: refs.bib\ncitation-style: apaa\n---\nAs @knuth:84 shows.\n";
        let errors = COMPILER.markdown_to_pdf(md, &root).err().expect("unknown style fails");
        let shown: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert!(shown.iter().any(|e| e.starts_with("line 3:") && e.contains("unknown style: apaa")), "{shown:?}");
        // An unknown key says which one.
        let md = "---\nbibliography: refs.bib\n---\nAs @nobody shows.\n";
        let errors = COMPILER.markdown_to_pdf(md, &root).err().expect("unknown key fails");
        assert!(
            errors.iter().any(|e| e.to_string().contains("nobody")),
            "{:?}",
            errors.iter().map(ToString::to_string).collect::<Vec<_>>()
        );
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn html_citations_number_as_the_pdf_does() {
        let root = std::env::temp_dir().join(format!("rinee-bib-order-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let entry = |k: &str| format!("@misc{{{k}, title = {{{k}}}, author = {{X, Y}}, year = {{2000}}}}\n");
        std::fs::write(root.join("refs.bib"), ["a", "b", "c"].map(entry).concat()).unwrap();
        let md = "---\nbibliography: refs.bib\n---\n[^n]: Also @c.\n\nSee @b[^n] and @a.\n";
        let doc = rinee_core::parse(md);
        let html = format_citations(&root, "refs.bib", None, "en", &rinee_core::refs::citation_keys(&doc)).unwrap();
        let paged = COMPILER
            .compile_paged(&rinee_core::to_typst(&doc), &root)
            .unwrap_or_else(|e| panic!("{}", e.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")));
        let mut runs = Vec::new();
        for page in paged.pages() {
            texts(&page.frame, &mut runs);
        }
        let text = runs.join(" ").split_whitespace().collect::<Vec<_>>().join(" ");
        for (word, key) in [("See", "b"), ("and", "a"), ("Also", "c")] {
            let want = format!("{word} {}", html.cites[key]);
            assert!(text.contains(&want), "PDF lacks {want:?} in {text:?}");
        }
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn the_starters_export_cleanly() {
        for name in rinee_core::starters::names() {
            let pdf = COMPILER
                .markdown_to_pdf(rinee_core::starters::starter(name).unwrap(), Path::new("/nonexistent-root"))
                .unwrap_or_else(|e| {
                    panic!("{name}: {}", e.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"))
                });
            assert!(
                pdf.warnings.is_empty(),
                "{name}: {:?}",
                pdf.warnings.iter().map(ToString::to_string).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn the_guide_exports_cleanly() {
        let pdf = COMPILER
            .markdown_to_pdf(rinee_core::GUIDE, Path::new("/nonexistent-root"))
            .unwrap_or_else(|e| panic!("{}", e.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")));
        assert!(pdf.warnings.is_empty(), "{:?}", pdf.warnings.iter().map(ToString::to_string).collect::<Vec<_>>());
    }

    #[test]
    fn anchor_links_go_to_their_heading_in_the_pdf() {
        let pdf =
            compile("See [the plan](#next-steps), [scope](#sc) and [gone](#gone).\n\n# Next steps\n\n## Scope {#sc}\n");
        assert!(pdf.warnings.is_empty(), "{:?}", pdf.warnings.iter().map(ToString::to_string).collect::<Vec<_>>());
        // Two link annotations: the missing heading's link is plain text.
        let raw = String::from_utf8_lossy(&pdf.bytes);
        assert_eq!(raw.matches("/Subtype/Link").count(), 2);
        assert!(raw.contains("/Dest(sc)") && raw.contains("/Dest(rinee-h-"));
        // An HTML anchor's link goes to its heading.
        let pdf = compile("<a name=\"top\"></a>\n\n# Title\n\n[Back to top](#top)\n");
        assert!(pdf.warnings.is_empty());
        assert_eq!(String::from_utf8_lossy(&pdf.bytes).matches("/Subtype/Link").count(), 1);
    }

    #[test]
    fn converted_latex_is_valid_typst() {
        use rinee_core::latex::{SYMBOLS, WRAPPERS, to_typst};
        let mut formulas: Vec<String> = SYMBOLS.iter().map(|(l, _)| format!("\\{l}")).collect();
        formulas.extend(WRAPPERS.iter().map(|(l, _)| format!("\\{l}{{x}}")));
        formulas.extend(
            [
                r"\frac{a+b}{2} + \sqrt[3]{y} + x^{2n} + e^{-x^2}",
                r"\int_0^\infty e^{-x} dx = \frac{\sqrt\pi}{2}",
                r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}",
                r"\mathbb{R}^n, \mathrm{d}x, \mathrm{max}, \operatorname{rank}(A), \alpha(x), \sin(x)",
                r"x \text{ if } x > 0, a/b",
                r"\left( \frac{a}{b} \right)^2 + \left\{ x \right. + \langle u, v \rangle",
                r"\begin{pmatrix} a & b \\ c & d \end{pmatrix} \begin{bmatrix} 1 & 0 \end{bmatrix}",
                r"\begin{Bmatrix} 1 \end{Bmatrix} \begin{vmatrix} 1 \end{vmatrix} \begin{Vmatrix} 1 \end{Vmatrix}",
                r"\begin{matrix} 1 & 2 \end{matrix} \begin{array}{cc} 1 & 2 \end{array}",
                r"|x| = \begin{cases} x, & x \ge 0 \\ -x, & \text{otherwise} \end{cases}",
                r"\begin{aligned} a &= b \\ &= c \end{aligned}",
                r"a \, b \; c \quad d \qquad e \ f \! g \{ h \} \| i \pmod{n} \% \#",
                r"\binom{n}{k} \cdot 3.14 \times 12 \ldots \hbar \varnothing",
            ]
            .map(str::to_owned),
        );
        // Each on its own, so a failure names its formula.
        let failed: Vec<String> = formulas
            .iter()
            .filter_map(|f| {
                let typst = to_typst(f).unwrap_or_else(|e| panic!("{f}: {e:?}"));
                let md = format!("$$\n{typst}\n$$\n");
                let problems: Vec<String> = match COMPILER.markdown_to_pdf(&md, &std::env::temp_dir()) {
                    Ok(pdf) => pdf.warnings.iter().map(ToString::to_string).collect(),
                    Err(e) => e.iter().map(ToString::to_string).collect(),
                };
                (!problems.is_empty()).then(|| format!("{f}  →  {typst}  :  {}", problems.join("; ")))
            })
            .collect();
        assert!(failed.is_empty(), "\n{}", failed.join("\n"));
    }

    fn compile(md: &str) -> Pdf {
        let dir = std::env::temp_dir();
        match COMPILER.markdown_to_pdf(md, &dir) {
            Ok(pdf) => pdf,
            Err(errs) => {
                let typst = rinee_core::to_typst(&rinee_core::parse(md));
                let body = typst.split("// Document\n").nth(1).unwrap_or(&typst);
                let msgs: Vec<String> = errs.iter().map(|e| e.to_string()).collect();
                panic!("compile failed:\n{}\n--- generated body ---\n{body}", msgs.join("\n"));
            }
        }
    }

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_000), (2024, 10, 4));
    }

    #[test]
    fn empty_document_compiles() {
        let pdf = compile("");
        assert!(pdf.bytes.starts_with(b"%PDF"));
    }

    #[test]
    fn every_feature_compiles() {
        let cases = [
            "---\ntitle: Office Add-in Benchmark\nsubtitle: Q4\nauthor: Me\ndate: 2026-11-26\ntoc: true\n---\n# Intro",
            "# Heading {#sec-a}\n\nSee @sec-a and @missing.",
            "Text with *emph*, **strong**, ~~strike~~, ==mark==, `code \"q\"`, and $x^2 + y_1$.",
            "{red}red{/} {#e33}hex{/} {rgb(1, 2, 3)}rgb{/} {bg:yellow}bg{/} {blue}out {red}in{/}{/}",
            "[link](https://typst.app) <https://a.b> <me@x.io>",
            "Line one  \nline two\\\nline three",
            "- a\n- b\n  - nested\n- [ ] todo\n- [x] done\n\n3. three\n4. four",
            "> quoted *text*\n>\n> second",
            "```rust\nfn main() { println!(\"hi\"); }\n```\n\n```\nplain\n```",
            "$$\na^2 + b^2 = c^2\n$$ {#eq-p}\n\n$$ sum_(k=1)^n k = (n(n+1))/2 $$\n\nBy @eq-p.",
            "| Tool | Word | Excel |\n|:--|--:|:-:|\n| Ours | {bg:#d4f7d4}1.2s{/} | 0.9s |\n| Other | 2.8s | < |\n| ^ | 3 | 4 |\n: Task time {#tbl-t}\n\nSee @tbl-t.",
            "| a | b |\n|---|---|\n| 1 | 2 |",
            "::: note\nA note.\n:::\n\n::: warning Careful\nHot.\n:::\n\n::: tip\nx\n:::\n\n::: important\ny\n:::\n\n> [!CAUTION]\n> Hot.\n\n<details>\n<summary>More *here*</summary>\n\nHidden.\n</details>\n\n<h2 align=\"center\">Centered</h2>\n\n<p align=\"right\">Right</p>",
            "::: theorem Pythagoras {#thm-p}\nFor right triangles $a^2 + b^2 = c^2$.\n:::\n\n::: proof\nDraw squares.\n:::\n\n::: definition\nA *prime* is ...\n:::\n\n::: lemma\nL\n:::\n\n::: example\nE\n:::\n\nBy @thm-p.",
            "Claim[^1] and[^2].\n\n[^1]: A source.\n[^2]: Another *one*.\n\n    And a second paragraph.",
            "---\n\n***",
            "- not a list *really*\n\n1. x\n\n\\- escaped \\# hash \\$ dollar \\{red}",
            "Weird: a--b, a - b, 5 * 3, 2 < 3 > 1, @ alone, #tag, // comment, /* c */, [bracket], ~tilde, = eq, + plus",
            "-- start\n\n+ start\n\n= start\n\n1. start\n\n12.5 percent",
            "# H\n\n## H2\n\n### H3\n\n#### H4",
        ];
        for md in cases {
            let pdf = compile(md);
            assert!(pdf.bytes.starts_with(b"%PDF"), "{md}");
        }
    }

    #[test]
    fn an_untitled_document_takes_its_first_heading_as_title() {
        let pdf =
            COMPILER.markdown_to_pdf("# Quarterly Plan\n\nText.", Path::new("/")).unwrap_or_else(|e| panic!("{e:?}"));
        let has = |s: &[u8]| pdf.bytes.windows(s.len()).any(|w| w == s);
        // In the document info and its XMP metadata, where readers look.
        assert!(has(b"/Title(Quarterly Plan)") && has(b"Quarterly Plan</rdf:li>"), "no title");
    }

    #[test]
    fn errors_point_at_the_markdown_line() {
        let errs = COMPILER
            .markdown_to_pdf("# T\n\nText.\n\n$$ x = \\alpha $$\n", Path::new("/nonexistent-root"))
            .err()
            .unwrap();
        let e = &errs[0];
        assert_eq!(e.line, Some(5), "{e}");
        assert!(e.hints[0].starts_with("`\\alpha` is LaTeX; Typst math writes `alpha`. Format › Convert"), "{e}");
        assert!(e.to_string().starts_with("line 5: error: unknown variable: lpha"), "{e}");

        let pdf = COMPILER.markdown_to_pdf("Intro\n\n![x](nope.png)\n", Path::new("/nonexistent-root")).unwrap();
        assert_eq!(pdf.warnings[0].line, Some(3), "{}", pdf.warnings[0]);

        // Text found twice gives no line rather than maybe the wrong one.
        let errs = COMPILER.markdown_to_pdf("lpha\n\n$\\alpha$\n", Path::new("/nonexistent-root")).err().unwrap();
        assert_eq!(errs[0].line, None, "{}", errs[0]);
    }

    #[test]
    fn a_corrupt_image_is_an_error_not_a_panic() {
        let dir = std::env::temp_dir().join(format!("rinee-corrupt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bad.svg"), "not an svg").unwrap();
        let errs = COMPILER.markdown_to_pdf("![x](bad.svg)", &dir).err().expect("should fail");
        assert!(errs.iter().any(|e| e.error));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn images_resolve_against_root() {
        let dir = std::env::temp_dir().join(format!("rinee-pdf-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"#;
        std::fs::write(dir.join("dot.svg"), svg).unwrap();
        let pdf = COMPILER
            .markdown_to_pdf("![A dot](dot.svg){width=50% #fig-dot}\n\nSee @fig-dot and ![](dot.svg){width=12}.", &dir);
        std::fs::remove_dir_all(&dir).ok();
        let pdf = pdf.unwrap_or_else(|e| panic!("{e:?}"));
        // The tagged figure carries its alt text, for screen readers.
        assert!(pdf.bytes.windows(12).any(|w| w == b"/Alt(A dot)/"), "no alt text");
    }
}
