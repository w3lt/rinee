//! rinc: the compiler for Rin, rinee's document language.
//!
//! Rin is Markdown extended for documents meant to be read: color, numbered
//! math, theorem environments, captioned figures and tables, and
//! cross-references. Each feature has exactly one way to be written. rinc has
//! no dependencies; its front end turns Rin source into a syntax tree
//! ([`ast::Document`]) whose nodes keep the source ranges they came from.
//!
//! # Blocks
//!
//! | Feature | Syntax |
//! |---|---|
//! | Front matter | `---`, `key: value` lines, `---` (or `...`), first in the document |
//! | Headings | `#` to `######`, a space, the title, optionally `{#label}` |
//! | Paragraphs | lines of text, ended by a blank line or a block that starts |
//! | Code | ```` ```lang ```` … ```` ``` ```` (or `~~~`), the closing fence at least as long |
//! | Math | `$$ … $$`, on one line or several, optionally `{#label}` after the closing `$$` |
//! | Quotes | `> ` before each line; a paragraph's later lines may leave it out |
//! | Lists | `-`, `*` or `+`, or `1.` / `1)`; `[ ]` or `[x]` after the marker for tasks |
//! | Definition lists | a term on its own line, then `: ` and its definition (several may follow) |
//! | Tables | pipe tables, a `:--`, `:-:` or `--:` row under the header; a cell of `<` or `^` merges left or up; `: Caption {#label}` on the line after |
//! | Figures | an image alone in a paragraph |
//! | Containers | `::: kind Title {#label}` … `:::`: `note`, `tip`, `warning`, `important`, `caution`, `details`, `theorem`, `lemma`, `definition`, `proof`, `example`; they nest |
//! | Footnotes | `[^id]: text`, further lines indented 4 spaces |
//! | Rules | `---`, `***` or `___` |
//! | Page breaks | `\newpage` on a line of its own |
//!
//! # Inlines
//!
//! | Feature | Syntax |
//! |---|---|
//! | Emphasis, strong | `*emph*`, `**strong**`, `***both***` |
//! | Strike, highlight | `~~strike~~`, `==highlight==` |
//! | Subscript, superscript | `H~2~O`, `m^2^` (no spaces inside) |
//! | Code | `` `code` ``, or between runs of more backticks to hold one: ``` `` a`b `` ``` |
//! | Math | `$x^2$`, in Typst's math syntax; `\$` for a dollar sign |
//! | Color | `{red}text{/}` (a CSS color name) or `{#e03e3e}…{/}` (`#rrggbb`, or `#rrggbbaa`); `{bg:yellow}…{/}` for a background |
//! | Links | `[text](url)` or `[text](url "title")`; `<https://…>` or `<name@domain>` for an address as its own text |
//! | Images | `![alt](url "title"){width=60% #fig-label}`, the title and braces optional |
//! | References | `@label` to a label, or to a bibliography key |
//! | Footnote references | `[^id]` |
//! | Line breaks | `\` ending a line |
//! | Escapes | `\` before any ASCII punctuation |
//!
//! Style markers open before text and close after it: `2 * 3` is text. Code
//! and math end on the line they start, and what they hold is taken as
//! written. Nothing becomes markup unless written as markup: `_`, bare URLs
//! and braces that hold no color (`{hello}`) are text.

pub mod ast;
mod block;
pub mod color;
pub mod inline;

pub use block::parse;
pub use color::Color;
