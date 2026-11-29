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
//! | Link definitions | `[label]: url "title"` on a line of its own |
//! | Rules | `---`, `***` or `___` |
//! | Page breaks | `\newpage` on a line of its own |
//!
//! # Inlines
//!
//! | Feature | Syntax |
//! |---|---|
//! | Emphasis, strong | `*emph*` or `_emph_`, `**strong**` or `__strong__` |
//! | Strike, highlight | `~~strike~~`, `==highlight==` |
//! | Subscript, superscript | `H~2~O`, `m^2^` (no spaces inside) |
//! | Code | `` `code` `` |
//! | Math | `$x^2$`, in Typst's math syntax |
//! | Color | `{red}text{/}`, `{#e33}…{/}`, `{rgb(224,62,62)}…{/}`; `{bg:yellow}…{/}` for a background |
//! | Links | `[text](url "title")`, `[text][label]`, `[label][]`, `[label]`; bare `https://…`, `www.…` and email addresses |
//! | Images | `![alt](url "title"){width=60% #fig-label}`, the braces optional |
//! | References | `@label` to a label, or to a bibliography key |
//! | Footnotes | `[^id]`, or `^[text]` in place |
//! | Line breaks | two spaces or `\` ending a line |
//! | Escapes | `\` before any ASCII punctuation |
//!
//! Braces that hold no color (`{hello}`) are text. Nothing inside code or
//! math is interpreted.

pub mod ast;
mod block;
pub mod color;
pub mod inline;

pub use block::parse;
pub use color::Color;
