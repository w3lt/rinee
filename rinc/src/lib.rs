//! rinc: the compiler for Rin, rinee's document language.
//!
//! Rin is Markdown extended for documents meant to be read: color, numbered
//! math, theorem environments, captioned figures and tables, and
//! cross-references. Each feature has exactly one way to be written. rinc has
//! no dependencies; [`analyze`] turns Rin source into an [`Analysis`]: a
//! syntax tree ([`ast::Document`]) whose nodes keep the source ranges they
//! came from, the source's scopes ([`scope`]), and what is wrong with the
//! source.
//!
//! # Blocks
//!
//! | Feature | Syntax |
//! |---|---|
//! | Front matter | `---`, `key: value` lines, `---`, first in the document; values are taken as written |
//! | Headings | `#` to `######`, a space, the title, optionally `{#label}` |
//! | Paragraphs | lines of text, ended by a blank line or a block that starts |
//! | Quotes | `> ` before each line; the lines are one paragraph's |
//! | Lists | `- ` or `1. ` and the item's text, on one line; `[ ]` or `[x]` after the marker for tasks |
//! | Definition lists | a term on its own line, then `: ` and a definition, on one line, under it (several may follow) |
//! | Tables | `@table(caption="…", align=[left, center, right]) {#label}`, every argument optional; then rows, `@header(a; b)` first and `@row(1; 2)` after, each of as many cells, separated by `;`, and each of one line or several; a cell of `<` or `^` merges left or up; then `@end(table)`. Or `@table("data.csv", columns=["name"], …) {#label}` alone, its rows a CSV file's: see `spec/tables.md` |
//! | Figures | `@img("path", caption="…", width="…", height="…")` at the start of a line, every argument but the path optional, then optionally ` {#label}`: an image, numbered; the caption is a string or `@format(…)`, the sizes a number and a unit; it may run over several lines |
//! | Command blocks | `@name(arguments)` at the start of a line, the arguments as a command's (they may take lines), then ` {#label}` if its kind takes one, then the body's lines, then `@end(name)` at the start of a line of its own: a block whose body its kind reads; only `@end(name)`, its own name, closes it, and anything after that on its line is an error |
//! | Math | `@math() {#label}` at the start of a line, the label optional, then the formula on one line or several, then `@end(math)`: a displayed formula |
//! | Charts | `@chart("data.csv", x="column", caption="…", xlabel="…", ylabel="…", width="…", height="…") {#label}`, or `category="column"` in place of `x` for a pie, every argument but the path and the column optional; then a series a line, `@bar("column", label="…", color="…")`, `@line(…)` alike, or one `@pie("column")`; then `@end(chart)`: a CSV file's data, as a numbered figure |
//! | Code blocks | `@code(lang)`, the language a name (not a number or a string), or `@code()` for plain text; then the code's lines, taken as written; then `@end(code)`: a command block that takes no label, and holds no line starting `@end(code)` |
//! | Callouts | `@callout(kind) {#label}` at the start of a line, the kind `note`, `tip`, `warning`, `important`, `caution`, `details`, `theorem`, `lemma`, `definition`, `proof` or `example`, the label optional; then optionally `@title(text)`, on the next line that isn't blank, the title as Rin text to the `)` closing it on its line; then blocks; then `@end(callout)`: a box, or a math environment; they nest |
//! | Footnotes | `[^id]: text`, on one line |
//! | Rules | `---` |
//! | Page breaks | `\newpage` on a line of its own |
//! | Sources | `@source(id, key=value, …)` at the document's start, after the front matter: a work to cite; it may run over several lines |
//! | Reference list | `@references()` on a line of its own: where the cited sources are listed |
//!
//! A block starts at the start of a line. A line starting with a space
//! continues a paragraph; anywhere else it is an error, read as a
//! paragraph. Quotes, list items, definitions, footnotes and table cells
//! hold text only: no blocks nest in them. Only callouts hold blocks.
//!
//! A block that is opened must be closed, and a line that starts like one
//! must be one: an unclosed `@source(`, `@img(` or command block (code,
//! math and callouts among them), an `@end(…)` that closes nothing, a
//! callout of no known kind, a `@title(…)` that isn't first in its
//! callout, a row not as wide as its table, a lone `>`, a malformed
//! `{#label}` and callouts nested more than [`MAX_NESTING`] deep are
//! errors. The parser still reads such a block as best it can, and
//! reports what is wrong in [`Analysis::diagnostics`].
//!
//! Sources, figures and command blocks are scopes: each reads its own
//! lines to its closer. A line starting `@end(name)` closes the nearest
//! open block of that name, with what is left open in it, its own
//! arguments too: in `@callout(note)` ⏎ `@math()` ⏎ `@end(callout)`, the
//! callout is closed and the formula isn't. In code it is code: with
//! `@code()` for `@math()`, both run to the end of the document, as does
//! all that nothing closes.
//!
//! A source's fields are `key=value`, separated by `,`. A value is a name
//! (`type=book`), a string taken as written on one line
//! (`publisher="AMS"`; `\"` and `\\` write a quote and a backslash), a
//! number (`year=1984`, `-0.5`), a list (`authors=[…]`), a call
//! (`@person(given="Ada", family="Lovelace")`, `@org("AMS")`), or
//! `@format(…)`, Rin text with its markup, on one line, to the `)` that
//! closes it: `title=@format(On *E. coli*)`. Lists and calls nest at most
//! [`MAX_NESTING`] deep, and may take lines. A string, list, call or
//! `@format(…)` left open keeps the source open.
//!
//! # Inlines
//!
//! | Feature | Syntax |
//! |---|---|
//! | Emphasis, strong | `*emph*`, `**strong**`, `***both***` |
//! | Strike, highlight | `~~strike~~`, `==highlight==` |
//! | Subscript, superscript | `H~2~O`, `m^2^` (no spaces inside) |
//! | Code | `` `code` ``, or between runs of more backticks to hold one: ``` `` a`b `` ``` |
//! | Math | `$x^2$`, in Rin math (see [`math`] and `spec/math.md`); `\$` for a dollar sign |
//! | Color | `{red}text{/}` (a CSS color name) or `{#e03e3e}…{/}` (`#rrggbb`, or `#rrggbbaa`); `{bg:yellow}…{/}` for a background |
//! | Links | `[text](url)` or `[text](url "title")`, the address without spaces, its parentheses balanced; `<https://…>` or `<name@domain>` for an address as its own text |
//! | References | `@ref(label)` to a label |
//! | Citations | `@cite(source)`; several separated by `;`, each with what it adds after a `,`: `@cite(a, page="12"; b)`; on one line |
//! | Footnote references | `[^id]` |
//! | Line breaks | `\` ending a line |
//! | Escapes | `\` before any ASCII punctuation |
//!
//! `@name(…)` calls a command where a word starts; text holds `@ref` and
//! `@cite`. Any other `@name` is an error (`\@` writes an at sign), while
//! an `@` inside a word (`me@example.org`) or before anything but a letter
//! is text.
//!
//! Style markers open before text and close after it: `2 * 3` is text.
//! Every inline ends on the line it starts. Code, math, `@ref(`, `@cite(`
//! open by themselves, and what they hold is theirs: when nothing closes
//! one on its line, it takes the rest of the line, an error read as its
//! source. Styles, colors and a link's brackets pair up on their line, and
//! those left unpaired are text. A `;` splits a table's row only outside
//! code, math, commands, parentheses and a link's destination; `\;` writes
//! one anywhere else. Nothing becomes markup unless written as markup: `_`,
//! bare URLs and braces that hold no color (`{hello}`) are text.
//! Styles, colors and links nest at most [`MAX_NESTING`] deep; one nested
//! deeper is an error, read as text.
//!
//! Parentheses balance in the text of a `@title(…)`, a `@format(…)` or a
//! row and in a link's address: each `(` needs a `)` of its own, and the first `)`
//! that closes none ends it. `\(` and `\)` are text and aren't counted, and
//! neither is what code, math, a command or a link's destination holds.

mod analysis;
pub mod args;
pub mod ast;
mod block;
mod callouts;
pub mod charts;
mod code;
pub mod color;
pub mod commands;
mod diagnostic;
pub mod figures;
pub mod front_matter;
pub mod inline;
pub mod math;
pub mod plots;
mod references;
pub mod scope;
pub mod semantics;
pub mod sources;
pub mod tables;
mod validate;
pub mod wire;

pub use analysis::{Analysis, analyze};
pub use validate::Invalid;

/// How deep Rin nests: blocks in blocks, styles in styles, a source's
/// lists and calls in each other, and a formula's groups, brackets,
/// arguments and postfix operators. Each nests at most this deep; deeper
/// is an error, and what is too deep is read as text.
pub const MAX_NESTING: usize = 32;
pub use color::Color;
pub use diagnostic::{Diagnostic, Severity};
