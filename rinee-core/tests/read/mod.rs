//! Reads the text of the PDFs rinpdf writes back from their bytes, on any
//! system. It shares no code with the writer, reads only what that writes,
//! and panics at anything else.

use std::collections::HashMap;

/// Text a page shows at one place: a word, or a part of one.
#[derive(Debug)]
pub struct Shown {
    pub text: String,
    /// Where its baseline is, in points from the page's bottom.
    pub y: f32,
}

/// What a page shows, in the order it is drawn.
#[derive(Debug, Default)]
pub struct Page {
    pub shown: Vec<Shown>,
    /// How many images it draws.
    pub images: usize,
}

impl Page {
    /// All its text, in the order drawn.
    pub fn text(&self) -> String {
        self.shown.iter().map(|s| s.text.as_str()).collect()
    }
}

/// The pages of the PDF file `pdf`.
pub fn pages(pdf: &[u8]) -> Vec<Page> {
    let file = File::read(pdf);
    let catalog = file.dict(file.reference(&file.trailer, "/Root"));
    let kids = between(file.dict(file.reference(catalog, "/Pages")), "/Kids [", "]");
    references(kids)
        .map(|id| {
            let page = file.dict(id);
            let fonts = between(page, "/Font <<", ">>").split_whitespace().collect::<Vec<_>>();
            let fonts = fonts
                .chunks(4)
                .map(|f| {
                    let text = file.reference(file.dict(f[1].parse().unwrap()), "/ToUnicode");
                    (f[0].to_owned(), characters(&file.stream(text)))
                })
                .collect();
            content(&file.stream(file.reference(page, "/Contents")), &fonts)
        })
        .collect()
}

/// A PDF file's objects.
struct File<'a> {
    pdf: &'a [u8],
    /// Where each object starts, by number.
    offsets: Vec<usize>,
    trailer: String,
}

impl<'a> File<'a> {
    fn read(pdf: &'a [u8]) -> File<'a> {
        let tail = String::from_utf8_lossy(&pdf[pdf.len() - 32..]).into_owned();
        let xref: usize = between(&tail, "startxref\n", "\n").parse().unwrap();
        let end = std::str::from_utf8(&pdf[xref..]).unwrap();
        let (table, trailer) = end.split_once("trailer").unwrap();
        let offsets = table.lines().skip(2).map(|l| l[..10].parse().unwrap()).collect();
        File { pdf, offsets, trailer: trailer.to_owned() }
    }

    /// Object `id`'s dictionary.
    fn dict(&self, id: usize) -> &'a str {
        let object = &self.pdf[self.offsets[id]..];
        let end = object.windows(3).position(|w| w == b">>\n").unwrap();
        std::str::from_utf8(&object[..end + 2]).unwrap()
    }

    /// Object `id`'s stream, unpacked.
    fn stream(&self, id: usize) -> String {
        let dict = self.dict(id);
        assert!(dict.contains("/Filter /FlateDecode"), "{dict}");
        let start = self.offsets[id] + dict.len() + "\nstream\n".len();
        let length: usize = between(dict, "/Length ", " ").parse().unwrap();
        let data = miniz_oxide::inflate::decompress_to_vec_zlib(&self.pdf[start..start + length]).unwrap();
        String::from_utf8(data).unwrap()
    }

    /// The object `key` refers to in `dict`.
    fn reference(&self, dict: &str, key: &str) -> usize {
        between(dict, &format!("{key} "), " ").parse().unwrap()
    }
}

/// What is in `s` after the first `open`, to the next `close`.
fn between<'s>(s: &'s str, open: &str, close: &str) -> &'s str {
    let (_, rest) = s.split_once(open).unwrap_or_else(|| panic!("no {open:?} in {s}"));
    rest.split_once(close).unwrap_or_else(|| panic!("no {close:?} after {open:?}")).0
}

/// The objects a list of `n 0 R` refers to.
fn references(list: &str) -> impl Iterator<Item = usize> {
    list.split(" 0 R").filter_map(|id| id.trim().parse().ok())
}

/// The text of each glyph, by its number, that a `/ToUnicode` map gives.
fn characters(cmap: &str) -> HashMap<u16, String> {
    let pairs = cmap.split("beginbfchar\n").skip(1).flat_map(|b| b.split("endbfchar").next().unwrap().lines());
    pairs
        .map(|pair| {
            let (glyph, text) = pair.split_once(' ').unwrap();
            (codes(glyph)[0], String::from_utf16(&codes(text)).unwrap())
        })
        .collect()
}

/// The two-byte numbers of a hex string, `<…>`.
fn codes(hex: &str) -> Vec<u16> {
    let digits = hex.strip_prefix('<').and_then(|h| h.strip_suffix('>')).unwrap();
    (0..digits.len()).step_by(4).map(|i| u16::from_str_radix(&digits[i..i + 4], 16).unwrap()).collect()
}

/// What a page's content draws.
fn content(content: &str, fonts: &HashMap<String, HashMap<u16, String>>) -> Page {
    let mut page = Page::default();
    // What the operators before it wrote; how `y` maps to the page's (its
    // factors of x and y, and what is added), and those saved.
    let mut args: Vec<&str> = Vec::new();
    let mut at = [0.0, 1.0, 0.0];
    let mut saved = Vec::new();
    let mut font = None;
    let mut y = 0.0;
    // Strings and kerns may touch: apart, each is a word.
    let content = content.replace('<', " <").replace('>', "> ").replace('[', " [ ").replace(']', " ] ");
    for word in content.split_whitespace() {
        if word.starts_with(|c: char| c.is_ascii_digit() || "-./<[]".contains(c)) {
            args.push(word);
            continue;
        }
        let n = |i: usize| args[i].parse::<f32>().unwrap();
        let up = |[a, b, c]: [f32; 3], x: f32, y: f32| a * x + b * y + c;
        match word {
            "q" => saved.push(at),
            "Q" => at = saved.pop().unwrap(),
            "cm" => at = [up(at, n(0), n(1)) - at[2], up(at, n(2), n(3)) - at[2], up(at, n(4), n(5))],
            "Tf" => font = Some(&fonts[args[0]]),
            "Tm" => y = up(at, n(4), n(5)),
            "Tj" | "TJ" => {
                let glyphs = args.iter().filter(|a| a.starts_with('<')).flat_map(|a| codes(a));
                let text = glyphs.map(|g| font.unwrap()[&g].as_str()).collect();
                page.shown.push(Shown { text, y });
            }
            "Do" => page.images += 1,
            "BT" | "ET" | "rg" | "RG" | "G" | "w" | "j" | "J" | "m" | "l" | "c" | "h" | "re" | "f" | "S" => {}
            _ => panic!("the operator `{word}`"),
        }
        args.clear();
    }
    page
}
