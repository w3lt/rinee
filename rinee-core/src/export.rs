//! What the frontend sends the backend to export, print or typeset
//! (design §15): an envelope of a few length-prefixed fields around one
//! frame, rinc's encoding of what was analyzed. Paths travel in it rather
//! than in headers, which can't carry every file name.
//!
//! ```text
//! u64 LE      a number
//! string      u32 LE length, then UTF-8
//! option      byte 0, or byte 1 and the value
//! frame       every byte left
//! ```
//!
//! The frame carries its own checks; the envelope only has to be read
//! exactly, every field present and every string UTF-8.

use crate::session::{ResourceContext, SessionId, Version};

/// The stack a backend runs a request on. Decoding, validating, lowering,
/// typesetting and dropping each recurse once per level of a frame, and
/// the deepest frames the wire admits need far more than a thread's
/// default; `tests/nesting.rs` runs them on this.
pub const STACK: usize = 32 << 20;

/// Where an exported PDF goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Written to this file.
    File(String),
    /// Printed, as a job of this title.
    Print(String),
}

/// A revision's analysis to export: from which version and resource
/// context, to where, and its frame ([`rinc::Analysis::encode`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub version: Version,
    pub context: ResourceContext,
    pub target: Target,
    pub analysis: Vec<u8>,
}

/// A formula to typeset: in which resource context, in which font (the
/// front matter's), and its frame ([`rinc::math::Standalone::encode`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormulaRequest {
    pub context: ResourceContext,
    pub font: Option<String>,
    pub formula: Vec<u8>,
}

/// A chart to draw for the editor, as the PDF would: in which resource
/// context, on what page (the front matter's paper, text size and font),
/// and its source, the chart's block from `@chart(` to `@end(chart)`. A
/// command block reads alone as it does in its document.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartRequest {
    pub context: ResourceContext,
    pub font: Option<String>,
    pub paper: rinpdf::doc::Paper,
    /// The body text's size, in points.
    pub em: f32,
    pub source: String,
}

/// The data files a document draws from, to read for its window: for which
/// load of the window's page, in which resource context, and their paths in
/// the document's order. Of a page's requests the one with the highest
/// `number` counts. Files read for a lower `generation` may have changed
/// since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataRequest {
    pub page: u64,
    pub number: u64,
    pub generation: u64,
    pub context: ResourceContext,
    pub paths: Vec<String>,
}

/// A chart request to draw now: from which version of its data file, for
/// which load of the window's page. (A plot has neither.)
#[derive(Clone, Debug, PartialEq)]
pub struct DrawRequest {
    pub page: u64,
    pub version: u64,
    pub chart: ChartRequest,
}

/// Bytes that aren't a request's envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Malformed;

impl std::fmt::Display for Malformed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a malformed request")
    }
}

impl Request {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.analysis.len() + 64);
        put_u64(self.version.session.0, &mut out);
        put_u64(self.version.revision, &mut out);
        put_context(&self.context, &mut out);
        match &self.target {
            Target::File(path) => {
                out.push(0);
                put_str(path, &mut out);
            }
            Target::Print(title) => {
                out.push(1);
                put_str(title, &mut out);
            }
        }
        out.extend_from_slice(&self.analysis);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Request, Malformed> {
        let mut r = Reader(bytes);
        let version = Version { session: SessionId(r.u64()?), revision: r.u64()? };
        let context = r.context()?;
        let target = match r.byte()? {
            0 => Target::File(r.string()?),
            1 => Target::Print(r.string()?),
            _ => return Err(Malformed),
        };
        Ok(Request { version, context, target, analysis: r.0.to_vec() })
    }
}

impl FormulaRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.formula.len() + 64);
        put_context(&self.context, &mut out);
        put_opt(self.font.as_deref(), &mut out);
        out.extend_from_slice(&self.formula);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<FormulaRequest, Malformed> {
        let mut r = Reader(bytes);
        let context = r.context()?;
        let font = r.opt()?;
        Ok(FormulaRequest { context, font, formula: r.0.to_vec() })
    }
}

impl ChartRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.source.len() + 64);
        put_context(&self.context, &mut out);
        put_opt(self.font.as_deref(), &mut out);
        out.push(match self.paper {
            rinpdf::doc::Paper::A4 => 0,
            rinpdf::doc::Paper::Letter => 1,
        });
        out.extend_from_slice(&self.em.to_bits().to_le_bytes());
        out.extend_from_slice(self.source.as_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<ChartRequest, Malformed> {
        let mut r = Reader(bytes);
        let context = r.context()?;
        let font = r.opt()?;
        let paper = match r.byte()? {
            0 => rinpdf::doc::Paper::A4,
            1 => rinpdf::doc::Paper::Letter,
            _ => return Err(Malformed),
        };
        let em = f32::from_bits(u32::from_le_bytes(r.take(4)?.try_into().map_err(|_| Malformed)?));
        let source = String::from_utf8(r.0.to_vec()).map_err(|_| Malformed)?;
        Ok(ChartRequest { context, font, paper, em, source })
    }
}

impl DrawRequest {
    /// The bytes of the request to draw `chart`, a chart request's bytes.
    pub fn encode(page: u64, version: u64, chart: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(chart.len() + 16);
        put_u64(page, &mut out);
        put_u64(version, &mut out);
        out.extend_from_slice(chart);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<DrawRequest, Malformed> {
        let mut r = Reader(bytes);
        let (page, version) = (r.u64()?, r.u64()?);
        Ok(DrawRequest { page, version, chart: ChartRequest::decode(r.0)? })
    }
}

impl DataRequest {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for n in [self.page, self.number, self.generation] {
            put_u64(n, &mut out);
        }
        put_context(&self.context, &mut out);
        for path in &self.paths {
            put_str(path, &mut out);
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<DataRequest, Malformed> {
        let mut r = Reader(bytes);
        let (page, number, generation) = (r.u64()?, r.u64()?, r.u64()?);
        let context = r.context()?;
        let mut paths = Vec::new();
        while !r.0.is_empty() {
            paths.push(r.string()?);
        }
        Ok(DataRequest { page, number, generation, context, paths })
    }
}

fn put_u64(n: u64, out: &mut Vec<u8>) {
    out.extend_from_slice(&n.to_le_bytes());
}

fn put_str(s: &str, out: &mut Vec<u8>) {
    // A path or a title, never near 4 GiB.
    let len = u32::try_from(s.len()).expect("a string under 4 GiB");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn put_opt(s: Option<&str>, out: &mut Vec<u8>) {
    match s {
        None => out.push(0),
        Some(s) => {
            out.push(1);
            put_str(s, out);
        }
    }
}

fn put_context(c: &ResourceContext, out: &mut Vec<u8>) {
    put_u64(c.id(), out);
    put_opt(c.path(), out);
}

/// The bytes not read yet.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], Malformed> {
        if n > self.0.len() {
            return Err(Malformed);
        }
        let (taken, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(taken)
    }

    fn byte(&mut self) -> Result<u8, Malformed> {
        Ok(self.take(1)?[0])
    }

    fn u64(&mut self) -> Result<u64, Malformed> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| Malformed)?))
    }

    fn string(&mut self) -> Result<String, Malformed> {
        let len = u32::from_le_bytes(self.take(4)?.try_into().map_err(|_| Malformed)?);
        let bytes = self.take(usize::try_from(len).map_err(|_| Malformed)?)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| Malformed)
    }

    fn opt(&mut self) -> Result<Option<String>, Malformed> {
        match self.byte()? {
            0 => Ok(None),
            1 => self.string().map(Some),
            _ => Err(Malformed),
        }
    }

    fn context(&mut self) -> Result<ResourceContext, Malformed> {
        let id = self.u64()?;
        Ok(ResourceContext::received(id, self.opt()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(target: Target) -> Request {
        Request {
            version: Version { session: SessionId(3), revision: 41 },
            context: ResourceContext::new(Some("/Users/zoë/Doküments/日本.rin".to_owned())),
            target,
            analysis: rinc::analyze("# Hi\n").encode(),
        }
    }

    #[test]
    fn requests_round_trip() {
        for target in [Target::File("/tmp/é.pdf".to_owned()), Target::Print("Tiếng Việt".to_owned())] {
            let r = request(target);
            assert_eq!(Request::decode(&r.encode()), Ok(r));
        }
        let unsaved = Request { context: ResourceContext::new(None), ..request(Target::Print(String::new())) };
        assert_eq!(Request::decode(&unsaved.encode()), Ok(unsaved));
        for font in [None, Some("Noto Sans Mono".to_owned())] {
            let formula = rinc::math::Standalone::parse("x^2", rinc::math::Mode::Inline).encode();
            let r = FormulaRequest { context: ResourceContext::new(Some("/d/a.rin".to_owned())), font, formula };
            assert_eq!(FormulaRequest::decode(&r.encode()), Ok(r));
        }
    }

    fn chart() -> ChartRequest {
        ChartRequest {
            context: ResourceContext::new(Some("/d/a.rin".to_owned())),
            font: Some("Noto Sans Mono".to_owned()),
            paper: rinpdf::doc::Paper::Letter,
            em: 10.5,
            source: "@chart(\"é.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n".to_owned(),
        }
    }

    #[test]
    fn chart_requests_round_trip() {
        let r = chart();
        assert_eq!(ChartRequest::decode(&r.encode()), Ok(r));
        let plain =
            ChartRequest { context: ResourceContext::new(None), font: None, paper: rinpdf::doc::Paper::A4, ..chart() };
        assert_eq!(ChartRequest::decode(&plain.encode()), Ok(plain));
        // Cut short before its source, or with a bad paper or source, it is malformed.
        let bytes = ChartRequest { source: String::new(), ..chart() }.encode();
        for n in 0..bytes.len() {
            assert_eq!(ChartRequest::decode(&bytes[..n]), Err(Malformed), "{n}");
        }
        let mut paper = bytes.clone();
        let at = bytes.len() - 5;
        assert_eq!(paper[at], 1);
        paper[at] = 2;
        assert_eq!(ChartRequest::decode(&paper), Err(Malformed));
        let mut text = chart().encode();
        text.push(0xFF);
        assert_eq!(ChartRequest::decode(&text), Err(Malformed), "not UTF-8");
    }

    #[test]
    fn draw_requests_round_trip() {
        let chart = chart();
        let bytes = DrawRequest::encode(3, 9, &chart.encode());
        assert_eq!(DrawRequest::decode(&bytes), Ok(DrawRequest { page: 3, version: 9, chart }));
        for n in 0..16 {
            assert_eq!(DrawRequest::decode(&bytes[..n]), Err(Malformed), "{n}");
        }
    }

    #[test]
    fn data_requests_round_trip() {
        let context = ResourceContext::new(Some("/d/a.rin".to_owned()));
        let paths = vec!["é.csv".to_owned(), String::new(), "data/b.csv".to_owned()];
        let r = DataRequest { page: 2, number: 7, generation: 3, context, paths };
        let bytes = r.encode();
        assert_eq!(DataRequest::decode(&bytes), Ok(r.clone()));
        let none = DataRequest { paths: Vec::new(), ..r };
        assert_eq!(DataRequest::decode(&none.encode()), Ok(none.clone()));
        // Cut between paths it is a shorter list; anywhere else, malformed.
        let whole =
            [none.encode().len(), none.encode().len() + 4 + "é.csv".len(), bytes.len() - 4 - "data/b.csv".len()];
        for n in (0..bytes.len()).filter(|n| !whole.contains(n)) {
            assert_eq!(DataRequest::decode(&bytes[..n]), Err(Malformed), "{n}");
        }
    }

    /// Every field is read exactly: cut short anywhere before the frame,
    /// a request is malformed.
    #[test]
    fn requests_cut_short_are_malformed() {
        let r = Request { analysis: Vec::new(), ..request(Target::File("/a.pdf".to_owned())) };
        let bytes = r.encode();
        for n in 0..bytes.len() {
            assert_eq!(Request::decode(&bytes[..n]), Err(Malformed), "{n}");
        }
        let f = FormulaRequest { context: ResourceContext::new(None), font: Some("F".to_owned()), formula: Vec::new() };
        let bytes = f.encode();
        for n in 0..bytes.len() {
            assert_eq!(FormulaRequest::decode(&bytes[..n]), Err(Malformed), "{n}");
        }
    }

    #[test]
    fn requests_with_bad_tags_or_text_are_malformed() {
        let mut bytes = request(Target::File("/a.pdf".to_owned())).encode();
        // The context's path: after the version and the context's id.
        assert_eq!(bytes[24], 1);
        bytes[24] = 2;
        assert_eq!(Request::decode(&bytes), Err(Malformed));
        let mut bytes =
            Request { context: ResourceContext::new(None), ..request(Target::File("é".to_owned())) }.encode();
        // The target's tag, then its path: four bytes of length, then é.
        assert_eq!(bytes[25], 0);
        bytes[25] = 2;
        assert_eq!(Request::decode(&bytes), Err(Malformed));
        bytes[25] = 0;
        bytes[30] = 0xFF;
        assert_eq!(Request::decode(&bytes), Err(Malformed), "not UTF-8");
    }
}
