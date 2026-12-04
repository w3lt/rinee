//! rinc: the compiler for Rin, rinee's document language.
//!
//! Rin is Markdown extended for documents meant to be read: color, numbered
//! math, theorem environments, captioned figures and tables, and
//! cross-references. Each feature has exactly one way to be written. rinc has
//! no dependencies; [`analyze`] turns Rin source into an [`Analysis`]: a
//! syntax tree ([`ast::Document`]) whose nodes keep the source ranges they
//! came from, and what is wrong with the source.
//!
//! # Blocks
//!
//! | Feature | Syntax |
//! |---|---|
//! | Front matter | `---`, `key: value` lines, `---`, first in the document; values are taken as written |
//! | Headings | `#` to `######`, a space, the title, optionally `{#label}` |
//! | Paragraphs | lines of text, ended by a blank line or a block that starts |
//! | Code | ```` ```lang ```` … ```` ``` ````: three or more backticks and the language (one word, optional), closed by as many |
//! | Math | `$$` on a line, the formula on one line or several, then `$$`, or `$$ {#label}` |
//! | Quotes | `> ` before each line (`>` alone on an empty one) |
//! | Lists | `- ` or `1. `; `[ ]` or `[x]` after the marker for tasks; further lines indented to the item's text |
//! | Definition lists | a term on its own line, then `: ` and a definition under it (several may follow); further lines indented 4 spaces |
//! | Tables | `\|`-delimited rows, `\|` at both ends; a `---`, `:-:` or `--:` row under the header; every row as wide; a cell of `<` or `^` merges left or up; `: Caption {#label}` on the line after |
//! | Figures | an image alone in a paragraph |
//! | Containers | `::: kind Title {#label}` … `:::`: `note`, `tip`, `warning`, `important`, `caution`, `details`, `theorem`, `lemma`, `definition`, `proof`, `example`; they nest |
//! | Footnotes | `[^id]: text`, further lines indented 4 spaces |
//! | Rules | `---` |
//! | Page breaks | `\newpage` on a line of its own |
//! | Sources | `@source(id, key=value, …)` at the document's start, after the front matter: a work to cite; it may run over several lines, none blank |
//! | Reference list | `@references()` on a line of its own: where the cited sources are listed |
//!
//! A block starts at the margin: a line starting with a space continues a
//! paragraph, or belongs to the list item, definition or footnote it is
//! indented under. Indentation is spaces. Every line of a block carries its
//! marker; nothing continues a block without it.
//!
//! A block that is opened must be closed, and a line that starts like one
//! must be one: an unclosed code block, `:::` or `$$`, a `:::` of no known
//! kind, a table row of another width, a malformed `{#label}` and blocks
//! nested more than [`MAX_NESTING`] deep are errors. The parser still
//! reads such a block as best it can, and reports what is wrong in
//! [`Analysis::diagnostics`].
//!
//! A source's fields are `key=value`, separated by `,`. A value is a name
//! (`type=book`), a string taken as written (`publisher="AMS"`; `\"` and
//! `\\` write a quote and a backslash), a number (`year=1984`), a list
//! (`authors=[…]`), a call (`@person(given="Ada", family="Lovelace")`,
//! `@org("AMS")`), or `@format(…)`, Rin text with its markup:
//! `title=@format(On *E. coli*)`. Lists and calls nest at most
//! [`MAX_NESTING`] deep.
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
//! | Links | `[text](url)` or `[text](url "title")`; `<https://…>` or `<name@domain>` for an address as its own text |
//! | Images | `![alt](url "title"){width=60% #fig-label}`, the title and braces optional |
//! | References | `@ref(label)` to a label |
//! | Citations | `@cite(source)`; several separated by `;`, each with what it adds after a `,`: `@cite(a, page="12"; b)` |
//! | Footnote references | `[^id]` |
//! | Line breaks | `\` ending a line |
//! | Escapes | `\` before any ASCII punctuation |
//!
//! `@name(…)` calls a command where a word starts; text holds `@ref` and
//! `@cite`. Any other `@name` is an error (`\@` writes an at sign), while
//! an `@` inside a word (`me@example.org`) or before anything but a letter
//! is text.
//!
//! Style markers open before text and close after it: `2 * 3` is text. Code
//! and math end on the line they start, and what they hold is taken as
//! written. Nothing becomes markup unless written as markup: `_`, bare URLs
//! and braces that hold no color (`{hello}`) are text.
//! Styles, colors and links nest at most [`MAX_NESTING`] deep; one nested
//! deeper is an error, read as text.

mod analysis;
pub mod args;
pub mod ast;
mod block;
pub mod color;
pub mod commands;
mod diagnostic;
mod formulas;
pub mod front_matter;
pub mod inline;
mod labels;
pub mod math;
mod references;
pub mod semantics;
pub mod sources;
mod validate;
#[expect(dead_code, reason = "Rin's listing, which uses the codec, is added next")]
#[cfg_attr(not(test), expect(unused_macros, unused_imports, reason = "only the vectors' schema uses `wire!` yet"))]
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
