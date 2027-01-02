//! Reads what the PDFs rinpdf writes show back from their bytes, on any
//! system: text, rules and boxes, where they are, and their colors. It shares no code with the writer, reads only what that writes,
//! and panics at anything else.

#![allow(dead_code)] // each test file that has it reads only some

use std::collections::HashMap;

/// Text a page shows at one place: a word, or a part of one.
#[derive(Debug)]
pub struct Shown {
    pub text: String,
    /// Its left and right edges, without the spaces it ends with.
    pub x: (f32, f32),
    /// Where its baseline is, in points from the page's bottom.
    pub y: f32,
}

/// A horizontal line, or a filled box with its foot at `y`.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub x: (f32, f32),
    pub y: f32,
    /// How thick the line, or how high the box.
    pub height: f32,
    /// How many of the page's texts were drawn before it.
    pub after: usize,
}

/// What a page shows, in the order it is drawn.
#[derive(Debug, Default)]
pub struct Page {
    pub shown: Vec<Shown>,
    pub rules: Vec<Shape>,
    pub boxes: Vec<Shape>,
    /// How many images it draws.
    pub images: usize,
    /// The color, red, green, blue and opacity, of each text, fill and line.
    pub colors: Vec<[u8; 4]>,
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
                    let dict = file.dict(f[1].parse().unwrap());
                    let text = characters(&file.stream(file.reference(dict, "/ToUnicode")));
                    let glyphs = file.dict(between(dict, "/DescendantFonts [", " ").parse().unwrap());
                    (f[0].to_owned(), Font { text, widths: widths(glyphs) })
                })
                .collect();
            content(&file.stream(file.reference(page, "/Contents")), &fonts, &opacities(page))
        })
        .collect()
}

/// A font's glyphs, by number: the text each shows, and how wide it is in
/// thousandths of the font's size.
struct Font {
    text: HashMap<u16, String>,
    widths: HashMap<u16, f32>,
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

/// The widths a font's `/W [first [width …] …]` gives.
fn widths(font: &str) -> HashMap<u16, f32> {
    let (_, list) = font.split_once("/W [").unwrap();
    let mut out = HashMap::new();
    for run in list.split(']').take_while(|run| run.contains('[')) {
        let (first, run) = run.split_once('[').unwrap();
        let first: u16 = first.trim().parse().unwrap();
        out.extend((first..).zip(run.split_whitespace().map(|w| w.parse::<f32>().unwrap())));
    }
    out
}

/// The two-byte numbers of a hex string, `<…>`.
fn codes(hex: &str) -> Vec<u16> {
    let digits = hex.strip_prefix('<').and_then(|h| h.strip_suffix('>')).unwrap();
    (0..digits.len()).step_by(4).map(|i| u16::from_str_radix(&digits[i..i + 4], 16).unwrap()).collect()
}

/// The opacities, by name, of the graphics states in a page's resources,
/// each the same for fills and lines.
fn opacities(page: &str) -> HashMap<String, f32> {
    let Some((_, states)) = page.split_once("/ExtGState << ") else { return HashMap::new() };
    let (states, _) = states.split_once(">> >>").unwrap();
    states
        .split(">>")
        .map(|state| {
            let (name, values) = state.trim().split_once(" << ").unwrap();
            let (fill, line) = values.trim().strip_prefix("/ca ").unwrap().split_once(" /CA ").unwrap();
            assert_eq!(fill, line, "{name}");
            (name.to_owned(), fill.parse().unwrap())
        })
        .collect()
}

/// What a page's content draws.
fn content(content: &str, fonts: &HashMap<String, Font>, opacities: &HashMap<String, f32>) -> Page {
    let mut page = Page::default();
    // What the operators before it wrote; how coordinates map to the page's
    // (a matrix, as `cm` takes one), and those saved.
    let mut args: Vec<&str> = Vec::new();
    let mut at = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut saved = Vec::new();
    // The colors of fills and lines, and how opaque they are.
    let (mut fill, mut line, mut opacity) = ([0.0; 3], [0.0; 3], 1.0);
    let mut font = None;
    let mut size = 0.0;
    let mut pen = (0.0, 0.0);
    let mut width = 0.0;
    let mut path: Vec<(f32, f32)> = Vec::new();
    let mut boxed = None;
    // Strings and kerns may touch: apart, each is a word.
    let content = content.replace('<', " <").replace('>', "> ").replace('[', " [ ").replace(']', " ] ");
    for word in content.split_whitespace() {
        if word.starts_with(|c: char| c.is_ascii_digit() || "-./<[]".contains(c)) {
            args.push(word);
            continue;
        }
        let n = |i: usize| args[i].parse::<f32>().unwrap();
        let on = |[a, b, c, d, e, f]: [f32; 6], x: f32, y: f32| (a * x + c * y + e, b * x + d * y + f);
        let color = |[r, g, b]: [f32; 3], opacity: f32| [r, g, b, opacity].map(|v| (v * 255.0).round() as u8);
        match word {
            "q" => saved.push((at, fill, line, opacity)),
            "Q" => (at, fill, line, opacity) = saved.pop().unwrap(),
            "gs" => opacity = opacities[args[0]],
            "rg" => fill = [n(0), n(1), n(2)],
            "RG" => line = [n(0), n(1), n(2)],
            "G" => line = [n(0); 3],
            "cm" => {
                let (o, x, y) =
                    (on(at, n(4), n(5)), on(at, n(0) + n(4), n(1) + n(5)), on(at, n(2) + n(4), n(3) + n(5)));
                at = [x.0 - o.0, x.1 - o.1, y.0 - o.0, y.1 - o.1, o.0, o.1];
            }
            "Tf" => (font, size) = (Some(&fonts[args[0]]), n(1)),
            "Tm" => pen = (n(4), n(5)),
            "Tj" | "TJ" => {
                let font = font.unwrap();
                let (mut x, mut end, mut text) = (pen.0, pen.0, String::new());
                for arg in args.iter().filter(|a| !matches!(**a, "[" | "]")) {
                    // A kern moves the pen back.
                    let Some(glyphs) = arg.starts_with('<').then(|| codes(arg)) else {
                        x -= arg.parse::<f32>().unwrap() * size / 1000.0;
                        continue;
                    };
                    for g in glyphs {
                        x += font.widths[&g] * size / 1000.0;
                        // A part of a stretched sign shows no text.
                        let shown = font.text.get(&g);
                        text += shown.map_or("", String::as_str);
                        if shown.is_none_or(|t| !t.trim().is_empty()) {
                            end = x;
                        }
                    }
                }
                let (from, to) = (on(at, pen.0, pen.1), on(at, end, pen.1));
                page.colors.push(color(fill, opacity));
                page.shown.push(Shown { text, x: (from.0, to.0), y: from.1 });
            }
            "Do" => page.images += 1,
            "w" => width = n(0),
            "m" => path = vec![on(at, n(0), n(1))],
            "l" => path.push(on(at, n(0), n(1))),
            "S" => {
                page.colors.push(color(line, opacity));
                if let [from, to] = path[..]
                    && from.1 == to.1
                {
                    page.rules.push(Shape { x: (from.0, to.0), y: from.1, height: width, after: page.shown.len() });
                }
                path.clear();
            }
            "re" => boxed = Some((on(at, n(0), n(1)), on(at, n(0) + n(2), n(1) + n(3)))),
            "f" => {
                page.colors.push(color(fill, opacity));
                if let Some((from, to)) = boxed.take() {
                    let after = page.shown.len();
                    page.boxes.push(Shape { x: (from.0, to.0), y: from.1, height: to.1 - from.1, after });
                }
            }
            "BT" | "ET" | "j" | "J" | "c" | "h" => {}
            _ => panic!("the operator `{word}`"),
        }
        args.clear();
    }
    page
}
