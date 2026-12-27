//! What the tests that run random text share: the generator, and the
//! pieces it writes text from. Each test file uses a part of it.
#![allow(dead_code)]

pub const PIECES: &[&str] = &[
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
    "\n@math()\n",
    "\n@end(math)\n",
    "\\",
    "[",
    "]",
    "(",
    ")",
    "{",
    "}",
    "@img(\"",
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
    ";",
    "@table()\n@header(a; b)\n",
    "\n@table(\"a.csv\", columns=[\"b\"]) {#f}\n",
    "@row(",
    ")\n@end(table)\n",
    ":",
    "\n@end(callout)\n",
    "\n@callout(note)\n",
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
    "@code(rust)\n",
    "    ",
    "---\ntitle: x\n---\n",
    "[x]: http://a",
    "[x]",
    "\\frac{a}{b}",
    "...",
];

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    pub fn text(&mut self) -> String {
        (0..1 + self.below(30)).map(|_| PIECES[self.below(PIECES.len())]).collect()
    }

    /// A character boundary of `s`.
    pub fn at(&mut self, s: &str) -> usize {
        let bounds: Vec<usize> = (0..=s.len()).filter(|&i| s.is_char_boundary(i)).collect();
        bounds[self.below(bounds.len())]
    }
}
