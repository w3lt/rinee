# rinee

A lightweight, open-source editor for Rin documents, with live, in-place rendering:
you write in one surface, and syntax appears only around the caret. Documents
export to PDF, written by rinee's own `rinpdf`, so reports, proposals and
math notes come out ready to share.

rinee is built for documents meant to be read: benchmarks, tool comparisons,
proposals, mathematical notes. Its language, Rin, is Markdown with what those
need: color, numbered math, theorem environments, captioned figures and
tables, cross-references and callouts. The files stay plain text.

## The language

Rin has one way to write each thing, and nothing becomes markup by
guesswork: what isn't written as markup is text. **Help › Rin Guide** opens a
document showing all of it, rendered, and **File › New from Template** starts
a technical report, a proposal or math notes with the usual sections in
place. The full grammar is in [`rinc/src/lib.rs`](rinc/src/lib.rs); rinc is
the compiler that reads it.

| Feature | Syntax |
|---|---|
| Front matter | `---`, `key: value` lines, `---`, first in the file (see below) |
| Headings | `#` to `######`, a space and the title |
| Emphasis, strong | `*emph*`, `**strong**` (an underscore is text) |
| Highlight, strike | `==text==`, `~~text~~` |
| Subscript, superscript | `H~2~O`, `m^2^` (no spaces inside) |
| Color | `{red}text{/}` (a CSS color name) or `{#e03e3e}…{/}` (`#rrggbb`, or `#rrggbbaa`) |
| Background | `{bg:yellow}text{/}` (same color forms) |
| Code | `` `code` ``; blocks between lines of three or more backticks, the language after the opening ones |
| Math | `$x^2$` inline (`\$` writes a dollar sign); a block is `$$` on a line, the formula on one line or several, then `$$`, numbered with `$$ {#eq-label}`. Formulas are written in Rin math, which reads the way it looks (`x^2`, `a/b`, `@alpha`, `@sqrt(x)`; the full syntax is in [`rinc/spec/math.md`](rinc/spec/math.md)). The editor shows a formula typeset as the PDF sets it, and its source while the caret is in it; one that doesn't parse stays as its source, underlined in red, and its tooltip says why. |
| Labels and references | `{#label}` after a heading, caption or closing `$$`; `@ref(label)` to refer to it. Any other `@name` in text is an error; `\@` writes an at sign |
| Links | `[text](url)` or `[text](url "title")`; `<https://…>` or `<name@example.com>` for an address shown as itself. A bare address is text |
| Links to headings | `[see the plan](#next-steps)` goes to `## Next steps` (its words, lower case, hyphens for spaces, `-1` for a repeat) or to the heading labelled `{#next-steps}`; ⌘-click follows it, and the PDF links to it. Typing `](#` suggests the headings. A link to no heading is underlined in red, so renaming a heading shows the links it breaks |
| Lists | `- item` or `1. item`; `- [ ] todo`, `- [x] done`; an item's further lines indented to its text |
| Quotes | `> ` before every line |
| Tables | rows between `\|`s, a `---`, `:-:` or `--:` row under the header (left, center, right); every row as wide; `<` merges a cell into its left neighbor, `^` into the one above; `: Caption {#tbl-x}` on the line after |
| Figures | `![Caption](image.png){width=60% #fig-x}` alone in a paragraph; the size (`width` or `height`: a number and `%`, `cm`, `mm`, `in`, `pt`, `em` or `px`) and the label are both optional |
| Callouts | `::: note`, `tip`, `warning`, `important`, `caution`, `details`, with an optional title: `::: tip Recommendation` … `:::` |
| Environments | `::: theorem`, `lemma`, `definition`, `proof`, `example`, numbered and referenceable |
| Definition lists | A term on its own line, then `: ` and its definition right under it (several may follow); further lines indented 4 spaces |
| Footnotes | `[^id]` in text, `[^id]: …` anywhere, further lines indented 4 spaces; away from the caret the reference reads as its number, as in the PDF, and shows the note on hover; one with no note is underlined in red (the PDF would drop it) |
| Citations | `@cite(knuth84)` cites a declared source; `@cite(a; b)` cites several, and `@cite(a, page="12"; b, chapter="3")` adds where in each (`page`, `chapter` or `section`, as strings). `@references()` on a line of its own places the list of cited sources: citing without it is a warning, and placing it twice is an error. A source that isn't declared is an error, and one nothing cites is a warning. A citation reads as the `citation-style` writes it, in the editor (away from the caret) and the PDF, where it links to its source in the list; `@references()` shows the list, which holds only cited sources. In IEEE style, sources are numbered in the order first cited: `[1]`, `[1], [3]`, `[1]–[3]` for three or more in a row, `[2, p. 12]`; the list is in that order, each entry as IEEE writes a work of its type |
| Line breaks | `\` at a line's end |
| Sources | `@source(knuth84, type=book, title="The TeXbook", authors=[@person(given="Donald", family="Knuth")], year=1984)` declares a work to cite, at the document's start after the front matter (anywhere else is an error); it may run over several lines, none blank. A value is a name, a string taken as written, a number, a list `[…]`, `@person(given=…, middle=…, family=…)`, `@org("…")`, or `@format(…)` for text with markup: `title=@format(On *E. coli*)`. Every source has a `type` (`article`, `book`, `chapter`, `paper`, `report`, `thesis`, `webpage` or `misc`) and a `title` (text); it may have `authors` and `editors` (lists of names), `year` (a number), `container` (text: the journal, book or site holding it), and `publisher`, `place`, `edition`, `volume`, `issue`, `pages`, `doi`, `isbn` and `url` (strings). Any other field, or a value of another kind, is an error |
| Rules, page breaks | `---`; `\newpage` on a line of its own starts a new page in the PDF (the editor shows a dashed line) |

Blocks start at the start of a line: an indented line belongs to the list
item, definition or footnote above it, or continues the paragraph. Text that
isn't a color (`{hello}`) stays literal, and `\` before any punctuation writes
it as itself. Straight quotes become curly in the PDF, as the document's
language writes them; `\"` keeps one straight. Nothing inside code or math
is interpreted.

Front matter is `key: value` lines, each key once; values are taken as written. Keys: `title`, `subtitle`, `author`, `date`, `abstract` (a
summary set under the title, headed "Abstract" in the document's language), `toc` (`true` for a
table of contents, or `false`), `numbering` (`true` to number headings, which are unnumbered otherwise, or `false`; numbers count from the
biggest heading used, so a document of `##` headings starts at 1),
`paper` (`a4` or `letter`), `lang` (a language tag, e.g. `de` or `pt-BR`: references then read
"Tabelle 1" in the editor and the PDF alike), `font` (a font family's name: for the PDF, from a
`fonts` folder beside the document or the fonts installed; the export fails, saying why, if it isn't found,
its license forbids embedding, or it lacks a face the document uses, such as bold for headings; the editor sets
formulas' text in it too, or in STIX Two Text if it can't be used), `fontsize` (`6pt` to `24pt`, e.g. `11pt` or `10.5pt`), `citation-style` (how citations and the list of sources are written: `ieee`, the default). Any other key, or a value not written this way, is an error; a language rinee has no words for is a warning, and references then read in English.

```rin
---
title: Add-in benchmark
author: Research team
toc: true
---

# Summary {#sec-summary}

Our add-in was {green}**fastest**{/} on 4 of 5 tasks (@tbl-speed).

| Tool  | Word  | Excel |
|-------|------:|------:|
| Ours  | {bg:#d4f7d4}1.2s{/} | 0.9s |
| Other | 2.8s  | 1.4s  |
: Task time in seconds {#tbl-speed}

::: theorem Convergence {#thm-conv}
If $@abs(r) < 1$ then

$$
@sum_@(n=0)^@infinity r^n = 1/@(1 - r)
$$ {#eq-geom}
:::

By @ref(thm-conv) and @ref(eq-geom), the series converges.
```

## Using the editor

- Markers hide when the caret moves away; click or arrow into formatted text to edit its syntax.
- **Enter** continues lists, quotes, definitions and table rows; on an empty item it ends the list. **Shift+Enter** inserts a line break (`\` ending the line); a table cell can't hold one.
- **Tab** / **Shift+Tab** indent and outdent list items.
- **⌘L** selects the caret's line (again, the next line too) and **⌘D** the word at the caret.
- **⌥↑** / **⌥↓** move the current line, or the selected lines, up or down: reorder list items, tasks and table rows (a table's header stays in place). **⌥⌘↑** / **⌥⌘↓** move the whole section around the caret, subsections included, past the one beside it.
- Drag selected text to move it, or hold **⌥** to copy it; a dragged word brings one of its spaces along. Text dragged in from another app lands where you drop it. A bold word, link or formula whose text you select and drag, cut or delete takes its hidden markers with it.
- Typing `(`, `[` or `{` adds its closer, which you can type over; with text selected it wraps the selection, and so do `*`, `` ` ``, `~`, `=` and `$` (twice for bold, strike or highlight). Backspace in an empty pair removes both. **Edit › Pair Brackets** turns this off.
- **⌘B / ⌘I / ⌘E / ⌘M / ⌘K** toggle bold, italic, code, math and links; **⌘⇧X** and **⌘⇧H** strike through and highlight; **Format › Subscript** and **Superscript** wrap the selection. **⌘⇧C** colors the selection, and **⌘\\** clears the styling it touches (or the caret is in), keeping links and formulas. **⌘1–6** set a heading level and **⌘0** clears it; **⌥⌘=** and **⌥⌘-** raise and lower it a step (a paragraph becomes Heading 6). **⌘⇧Q** quotes the selected lines, **⌘⇧]**, **⌘⇧[** and **⌘⌥X** make them a bulleted, numbered or task list (replacing another list's markers); pressed again, each takes its marker off.
- **⌘-click** opens a link, or goes to the heading a `#` link names; clicking a checkbox toggles the task. Pasting a URL over selected text links it.
- **⌘F** finds, **⌘⌥F** replaces, **⌘G** / **⌘⇧G** step through matches. **Aa** matches case, **W** whole words, and **.\*** takes a regular expression, with `$1` or `${name}` in the replacement for what a group matched (`Fig\. (\d+)` → `@ref(fig-$1)`).
- In a table, **Tab** / **⇧Tab** move between cells, Tab in the last cell or **Enter** in any row adds a row, and **⌘⌥T** lines up the columns. **Format › Table** also inserts and deletes rows and columns, keeping merged cells spanning, and aligns the caret's column left, center or right (choosing its alignment again takes it off).
- **⌘=** / **⌘-** zoom the text in and out; **⌘⇧0** returns to actual size.
- **Your own look:** a `custom.css` in rinee's data folder (`~/Library/Application Support/com.w3lt.rinee` on macOS, `%APPDATA%\com.w3lt.rinee` on Windows, `~/.local/share/com.w3lt.rinee` on Linux) is laid over rinee's styles, and read again whenever you come back to a window, as Typora's themes are (**View › Appearance › Custom CSS…** opens it, starting one if needed); the variables at the top of `styles.css` (`--fg`, `--bg`, `--accent`, `--font-text`, …) are the easiest to change.
- **View › Appearance** picks a light or dark look for every window, or follows the system's (the default).
- rinee follows the system's accessibility settings: with **Increase Contrast** on, faint text and lines are drawn stronger, and in Windows' **High Contrast** themes the picked item, toggles that are on and highlighted text keep showing.  Its own controls are labeled for screen readers, and an image's alt text (`![this text](…)`) is what a screen reader says for it in exported PDF, Word and HTML.
- Spelling is checked as you type (not in code, math or front matter); **View › Check Spelling** turns it off.
- Pasting inserts the clipboard's text as it is, without its formatting.
- The **Insert** menu adds tables, math and code blocks, footnotes, callouts and theorem-like environments, with the caret placed inside. **Insert › Document Info** starts the file with a title, author and today's date.
- Typing a link's address (`[text](`) suggests the documents in this one's folder and below, and an image's (`![alt](`) the pictures there, written as the link needs them.
- **⌘⇧P** (File › Quick Open…) finds a document under the Files panel's folder, or this one's, by a few letters of its name or path: **↑/↓** pick, **Enter** opens it.
- **Emoji:** type `:` and a few letters of a GitHub shortcode (`:tada`) to pick from matching emoji; **Enter** puts the emoji itself in the text.
- **File › Rename…** renames the document in its folder (it stays a `.rin` file); unsaved changes stay unsaved, and Open Recent follows it.
- **⌘⌥⇧F** (Edit › Find in Folder…) finds text in every document under the Files panel's folder, or this one's: each line found is listed with its document and line number, and **Enter** opens it with the text selected. With nothing selected it shows the last search again.
- **⌘⇧F**, or the sidebar button at the left of the status bar, shows the Files panel: the folders and documents in this one's folder (click a folder to open it), to switch between documents; right-click one to open it in a new window, rename it or show it in Finder, or a folder to make a new document in it; **+ New Document** at its foot makes an untitled one there and opens it to be named (unsaved changes are asked about first; a document open in another window comes forward). From the keyboard (**⌥⇧Tab** from the document reaches it), **↑/↓**, **Home** and **End** move through it, **→/←** open and close a folder, and **Enter** opens a document.
- The sidebar button at the right end of the status bar shows the Sources pane: the declared sources, each with its id and its entry as the citation style writes it (one nothing cites says so); the search above narrows them by id or entry. Click one to edit its declaration in place (**⌘↩** saves, **Esc** cancels), **Show** it in the document or **Remove** it; **+ New Source** declares one after the others, and so does **Add Source…** in the document's right-click menu, opening the pane if it is closed. Each change is one edit that **⌘Z** undoes, and what is wrong in a source is listed under it. Drag the pane's left edge to widen it, up to half the window, or to the right to hide it.
- **⌘⇧O** shows the outline; drag an entry to move its section, or move through it with **↑/↓** and **Enter**. Drag a sidebar's edge to widen or narrow it (double-click the edge for the usual width), or all the way left to hide it; the width is kept for next time. Sections, figures, tables and equations are numbered as in the PDF, and references read as what they point to ("Table 2"). A reference to a missing label is underlined in red. Typing **@cite(** (or `;` in one) suggests the declared sources, and **@ref(** the document's labels: **↑/↓** pick, **Enter** or **Tab** takes one.
- Typing a language after a code fence (```` ```ru ````) suggests the ones rinee highlights.
- Code blocks are highlighted for Rust, Python, JavaScript/TypeScript, C-family languages, Go, Java, shell, SQL, R, MATLAB/Octave, Julia, JSON, Mermaid, YAML and TOML, in the editor.
- Paste a screenshot, drop image files or use **Insert › Image…** (⇧⌘I) to add figures. They are stored in an `assets` folder next to the document (files already beside it are linked in place). Images from the web aren't loaded. Dropping a `.rin` document opens it.
- **⌘P** prints the document as its PDF, so the pages match the export.
- **⌘⇧E** exports to PDF; **⌘⌥E** exports again to the same file without asking. The PDF is set in STIX Two Text and Noto Sans Mono, its formulas in STIX Two Math, with Noto Serif CJK (Japanese forms) for Chinese, Japanese and Korean; rinee embeds them. They cover Latin (Vietnamese included), Greek, Cyrillic and CJK; a character none has shows as a box, and the export warns about it. Figures show their PNG or JPEG image, a file in the document's folder named by its path from there (no `/` first, `..` or `:`), at their set `width` or `height`; an image that is missing, outside that folder, from the web, in another format, or inside text (not alone in its paragraph) is an error. The front matter's `font` sets the text instead of STIX Two Text (see above), and `fontsize`, `lang`, `abstract` and `toc` are followed. Formulas are typeset in STIX Two Math, their quoted text in the text's font.
- A document with errors isn't exported or printed: rinee lists each error with its line instead. Warnings are listed too, but the PDF is made. While you write, the status bar counts the errors and warnings; click the count to select the next one and see what is wrong. A few are found only when the PDF is made: images it can't read, the `font`, characters no font has, and formulas it can't typeset yet.
- Saving or exporting a document that has no file yet offers its `title`, or else its first heading, as the file name.
- rinee opens and saves Rin documents, `.rin` files, and no other kind.
- **File › Auto Save** saves a document that already has a file after each pause in typing. It is off until you turn it on.
- Unsaved work is kept aside as you type. If rinee closes without saving, it offers to restore that work at the next launch.
- If another program changes the open file, rinee reloads it when there are no unsaved changes. Otherwise saving asks before replacing the other version.
- Documents up to 20 MB open; a larger file (a log, a data dump) is refused with its size rather than hanging the editor. Documents are UTF-8 text: rinee refuses a file in another encoding, reads `\r\n` line endings as `\n`, and saves UTF-8 with `\n` line endings and no byte order mark.
- **File › Show in Finder** shows the document's file in its folder; **File › Revert to Saved** drops the unsaved changes, after asking.
- **File › Open Recent** lists the last ten documents. The window reopens at its last size and position.
- **⌘⇧N** (File › New Window) opens another window. A file you open (File › Open, Open Recent, from Finder, or dropped on the window) goes into the current window only while it holds a blank untitled document; otherwise it gets a window of its own, and a file that is already open brings its window forward. Each window keeps its own unsaved work, and Quit asks about each.
- rinee updates itself. It checks at launch and every hour, and says when a new version is available; **Download** fetches it in the background, and **Restart to Update** starts the new version and opens again the documents that were open. Otherwise the new version is the one that starts next time. **rinee › Check for Updates…** shows where things stand, and **Include dev versions** offers the newest work from `main` as well as stable releases.

## Building

Requirements: Rust (stable), the `wasm32-unknown-unknown` target, and
[Trunk](https://trunkrs.dev).

```sh
rustup target add wasm32-unknown-unknown
cargo install trunk tauri-cli

cargo tauri dev        # run the app
cargo tauri build      # build an installable bundle
```

A build also makes the signed update the app installs, so `cargo tauri build`
needs the signing key in `TAURI_SIGNING_PRIVATE_KEY` (and its password in
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`), or `--no-sign` to skip it.

Without the Tauri CLI, run `trunk serve` in one terminal and
`cargo run -p rinee` in another.

Export from the command line:

```sh
cargo run --release -p rinee-core --example pdf -- report.rin report.pdf
```

## Layout

| Crate | Role |
|---|---|
| `rinc` | The Rin compiler: reads Rin into a syntax tree that keeps where each part came from. No dependencies. |
| `rinee-core` | Editing operations, live-view renderer and PDF export, on rinc's tree. Pure Rust, no I/O. |
| `rinpdf` | Writes PDFs in the standard PDF fonts from a document model of its own, which rinee-core lowers Rin to. No dependencies. |
| `rinee-ui` (root) | The editing surface: a Leptos app compiled to WebAssembly. |
| `src-tauri` | The desktop app: files, menus, dialogs, export. |

## Tests

```sh
cargo test --workspace --exclude rinee-ui   # compiler, renderer, export, IPC
trunk build && node e2e/run.mjs             # the editor in headless Chrome
```

The end-to-end tests need Node 22+ and Chrome; set `CHROME` to its path if it
isn't in the default location.

## License

MIT ([LICENSE-MIT](LICENSE-MIT)) or Apache-2.0 ([LICENSE-APACHE](LICENSE-APACHE)), at your option.
