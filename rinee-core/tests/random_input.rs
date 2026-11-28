//! Random Markdown-like text through the parser, every export and the
//! editing commands: none may panic (in the editor a panic ends the
//! window) or leave the selection inside a character. A fixed seed keeps
//! runs repeatable; each failure found this way has its own test too.

use rinee_core::buffer::{Buffer, Selection};
use rinee_core::edit as e;

const PIECES: &[&str] = &[
    "#",
    "# ",
    "## ",
    "\n",
    "\n\n",
    " ",
    "  ",
    "\t",
    "*",
    "**",
    "_",
    "`",
    "```",
    "~~~",
    "~~",
    "==",
    "$",
    "$$",
    "\\",
    "[",
    "]",
    "(",
    ")",
    "{",
    "}",
    "![",
    "](",
    "<",
    ">",
    "<b>",
    "<a href=\"u\">",
    "</a>",
    "<span style=\"color:red\">",
    "<span>",
    "</span>",
    "<font color=blue>",
    "</font>",
    "</b>",
    "<img src=",
    "\"",
    "<!--",
    "-->",
    "|",
    "| a | b |\n|---|---|\n",
    ":",
    ":::",
    "::: note\n",
    "- ",
    "1. ",
    "- [ ] ",
    "> ",
    "<details>\n",
    "<summary>",
    "</summary>\n",
    "</details>\n",
    "<p align=\"center\">",
    "</p>",
    "<div align=\"right\">\n",
    "<h1 align=\"center\">",
    "<a name=\"top\"></a>",
    "<table>\n",
    "<tr><td colspan=2>",
    "<td rowspan=3>",
    "&nbsp;",
    "<code>",
    "<small>",
    "<pre>",
    "<ul>\n",
    "<dl>",
    "<dt>",
    "<dd>",
    "</dl>\n",
    "<li>",
    "</ol>\n",
    "</pre>\n",
    "</small>",
    "</code>",
    "&#x1F600;",
    "&amp",
    "</td><th>",
    "</tr>\n",
    "</table>\n",
    "](#top)",
    "</h1>\n",
    "</div>\n",
    "> [!NOTE]\n",
    "> [!TIP] t\n",
    "[!WARNING]",
    "---",
    "[^1]",
    "[^1]: ",
    "@fig-x",
    "{#fig-x}",
    "{width=50%}",
    "^",
    "a",
    "word",
    "é",
    "日本",
    "🎉",
    "\u{200b}",
    "\r\n",
    "&amp;",
    "<br>",
    "[TOC]",
    "{red}",
    "{/}",
    ":tada:",
    "<kbd>",
    "</kbd>",
    "<https://a.b>",
    "Term\n: ",
    "```rust\n",
    "    ",
    "---\ntitle: x\n---\n",
    "[x]: http://a",
    "[x]",
    "\\frac{a}{b}",
    "...",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn text(&mut self) -> String {
        (0..1 + self.below(30)).map(|_| PIECES[self.below(PIECES.len())]).collect()
    }

    /// A character boundary of `s`.
    fn at(&mut self, s: &str) -> usize {
        let bounds: Vec<usize> = (0..=s.len()).filter(|&i| s.is_char_boundary(i)).collect();
        bounds[self.below(bounds.len())]
    }
}

#[test]
fn random_text_parses_draws_and_exports() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..3000 {
        let s = r.text();
        let doc = rinee_core::parse(&s);
        let (a, b) = (r.at(&s), r.at(&s));
        let _ = rinee_core::html::render(&s, &doc, a.min(b)..a.max(b), &rinee_core::html::NoResources);
        let _ = rinee_core::export::to_html(&doc);
        let _ = rinee_core::typst::to_typst(&doc);
        let _ = rinee_core::markdown::export(&s, &doc, &|u| u.to_owned());
        let _ = rinee_core::docx::to_docx(&doc);
    }
}

#[test]
fn random_edits_keep_the_selection_on_characters() {
    let mut r = Rng(0x2545_F491_4F6C_DD1D);
    for _ in 0..3000 {
        let mut buf = Buffer::new(r.text());
        for _ in 0..8 {
            let (a, b) = (r.at(buf.text()), r.at(buf.text()));
            buf.set_selection(Selection::new(a, if r.below(2) == 0 { a } else { b }));
            let before = (buf.text().to_owned(), buf.selection());
            let doc = rinee_core::parse(buf.text());
            let op = r.below(24);
            match op {
                0 => e::newline(&mut buf, &doc, false),
                1 => e::newline(&mut buf, &doc, true),
                2 => drop(e::indent(&mut buf, &doc, false)),
                3 => drop(e::indent(&mut buf, &doc, true)),
                4 => e::toggle_wrap(&mut buf, "**", "**"),
                5 => e::shift_heading(&mut buf, r.below(2) == 0),
                6 => e::clear_formatting(&mut buf, &doc),
                7 => e::toggle_line_marker(&mut buf, e::LineMarker::Quote),
                8 => drop(e::move_lines(&mut buf, r.below(2) == 0)),
                9 => drop(e::move_section(&mut buf, &doc, r.below(2) == 0)),
                10 => drop(e::type_bracket(&mut buf, ["(", "[", "*", "`", "$"][r.below(5)])),
                11 => drop(e::delete_pair(&mut buf)),
                12 => e::paste(&mut buf, PIECES[r.below(PIECES.len())]),
                13 => drop(e::kill_line(&mut buf, &doc)),
                14 => drop(e::convert_latex_math(&mut buf, &doc)),
                15 => drop(e::format_table(&mut buf, &doc)),
                16 => drop(e::insert_column(&mut buf, &doc, r.below(2) == 0)),
                17 => drop(e::delete_column(&mut buf, &doc)),
                18 => drop(e::insert_row(&mut buf, &doc, r.below(2) == 0)),
                19 => drop(e::delete_row(&mut buf, &doc)),
                20 => buf.delete_backward(),
                21 => buf.insert(PIECES[r.below(PIECES.len())]),
                22 => e::insert_footnote(&mut buf),
                _ => {
                    let to = r.at(buf.text());
                    let from = e::widen_deletion(&doc, a.min(b)..a.max(b));
                    e::move_text(&mut buf, &doc, from, to, r.below(2) == 0);
                }
            }
            let (t, sel) = (buf.text(), buf.selection());
            assert!(
                [sel.anchor, sel.head].iter().all(|&p| p <= t.len() && t.is_char_boundary(p)),
                "command {op} on {before:?} left {sel:?} in {t:?}"
            );
            let doc = rinee_core::parse(t);
            let _ = rinee_core::html::render(t, &doc, sel.range(), &rinee_core::html::NoResources);
        }
    }
}
