# rinee

A lightweight, open-source Markdown editor with live, in-place rendering:
you write in one surface, and syntax appears only around the caret. Documents
export to PDF typeset by [Typst](https://typst.app), so reports, proposals and
math notes come out print-ready.

rinee is built for documents meant to be read: benchmarks, tool comparisons,
proposals, mathematical notes. It extends Markdown with what those need:
color, numbered math, theorem environments, captioned figures and tables,
cross-references and callouts. The files stay plain text.

## The dialect

CommonMark-style Markdown, plus what follows. **Help › Markdown Guide** opens
a document showing all of it, rendered, and **File › New from Template**
starts a technical report, a proposal or math notes with the usual sections
in place.

| Feature | Syntax |
|---|---|
| Front matter | `---` / `key: value` lines / `---` (see below) |
| Color | `{red}text{/}`, `{#e33}…{/}`, `{#e03e3e}…{/}`, `{rgb(224,62,62)}…{/}` |
| Background | `{bg:yellow}text{/}` (same color forms) |
| Highlight, strike | `==text==`, `~~text~~` |
| Subscript, superscript | `H~2~O`, `m^2^` (no spaces inside) |
| Math | `$x^2$` inline; `$$ … $$` blocks, numbered with `{#eq-label}` (Typst math syntax: `alpha`, `frac(a, b)`, not LaTeX's `\alpha`; a formula that fails is underlined in red and its tooltip says why). **Format › Convert LaTeX Math** rewrites LaTeX formulas as Typst — the selected ones, the one at the caret, or all — including `\frac`, `\sqrt[n]`, `\mathbb`, `\text`, `\left…\right`, matrices, `cases` and `aligned`; commands it doesn't know are left as written and named |
| Labels and references | `{#label}` after a heading, caption or `$$` block; `@label` to refer to it |
| Reference links | `[text][label]`, `[label][]` or just `[label]`, with `[label]: url` on a line of its own anywhere (any case); the definition lines don't appear in exports |
| Links to headings | `[see the plan](#next-steps)` goes to `## Next steps` (its words, lower case, hyphens for spaces, `-1` for a repeat) or to the heading labelled `{#next-steps}`; ⌘-click follows it, and HTML and PDF exports link to it. Typing `](#` suggests the headings. A link to no heading is underlined in red, so renaming a heading shows the links it breaks |
| Tables | pipe tables with `:--`, `:-:`, `--:` alignment; `<` merges a cell into its left neighbor, `^` into the one above; `: Caption {#tbl-x}` on the line after |
| Figures | `![Caption](image.png){width=60% #fig-x}` alone in a paragraph; the size and the label are both optional |
| HTML images | `<img src="logo.png" alt="Logo" width="120">`, as in GitHub READMEs: an image with its `width` and `height` (alone in a paragraph, a figure) |
| HTML colors | `<span style="color:red">text</span>` (as Typora writes it; `background-color` too) and `<font color="blue">`: the same as rinee's color tags |
| Bare links | `https://…`, `http://…`, `www.…` and email addresses in text are links, as on GitHub (trailing punctuation left out) |
| HTML links | `<a href="https://…">text</a>`, as in GitHub READMEs (a badge `<img>` inside too): an ordinary link |
| Aligned HTML | `<p align="center">`, `<div align="center">` and `<h1 align="center">` to `<h6>` (or `right`), as READMEs center a title, logo and badges: what they hold, so aligned, the tags hidden away from the caret; `<center>` centers what it holds, `<blockquote>` quotes it, `<ul>` and `<ol>` of `<li>` items are lists (lists in them too), a `<dl>` is a definition list, a plain `<p>` or `<div>` shows what it holds, `<hr>` is a rule, `<pre>` is a code block, a `<picture>` is its `<img>`, a `<table>` is a table (a first row of `<th>` its header), and a link to an `<a name="…"></a>` goes to its heading |
| Entities | `&nbsp;`, `&copy;`, `&#169;` and `&#xA9;`, every HTML name and number: the character, in the editor (its source by the caret) and every export; in code, as written |
| Folded sections | `<details>` with a `<summary>` line, as READMEs fold one away: a box headed by its summary; folded in HTML exports, open in PDF and Word |
| Callouts | `::: note`, `tip`, `warning`, `important`, `caution`, with an optional title: `::: tip Recommendation` … `:::`; or as GitHub writes them, a quote starting `> [!NOTE]` (`TIP`, `IMPORTANT`, `WARNING`, `CAUTION`), a title after it if you like |
| Environments | `::: theorem`, `lemma`, `definition`, `proof`, `example`, numbered and referenceable |
| Definition lists | A term on its own line, then `: ` and its definition (several may follow); indent further paragraphs 4 spaces |
| Footnotes | `[^id]` in text, `[^id]: …` anywhere; away from the caret the reference reads as its number, as in the PDF, and shows the note on hover; one with no note is underlined in red (the PDF would drop it); `^[text]` writes a short note in place |
| Line breaks | Two spaces or `\` at a line's end, or `<br>` anywhere, as in a table cell |
| Task lists | `- [ ] todo`, `- [x] done` |
| Page breaks | `\newpage` (or `\pagebreak`) on a line of its own starts a new page in the PDF and Word file; the editor shows a dashed line |
| Code | fenced blocks with a language |

Text that isn't a color (`{hello}`) stays literal, and `\{` escapes a brace.
Straight quotes become curly in the PDF, Word and HTML exports and rich
copies, as the document's language writes them; `\"` keeps one straight.
Nothing inside code is interpreted.

Front matter keys: `title`, `subtitle`, `author`, `date`, `abstract` (a
summary set under the title, headed "Abstract" in the document's language), `toc` (`true` for a
table of contents), `numbering` (`false` to leave headings unnumbered; numbers count from the
biggest heading used, so a document of `##` headings starts at 1),
`paper` (`a4`, `letter`, …), `lang` (e.g. `de`: references then read
"Tabelle 1" in the editor, the PDF and HTML alike), `font`, `fontsize` (e.g. `11pt`), `bibliography` (a BibTeX `.bib` or
Hayagriva `.yml` file beside the document: `@key` then cites its entry, and
the PDF and exported HTML end with the bibliography; keys it lacks are
underlined as you type), `citation-style` (`apa`,
`chicago-author-date`, `mla`, … or a `.csl` file; numbered `[1]` otherwise).

```markdown
---
title: Add-in benchmark
author: Research team
toc: true
---

# Summary {#sec-summary}

Our add-in was {green}**fastest**{/} on 4 of 5 tasks (@tbl-speed).

| Tool  | Word  | Excel |
|:------|------:|------:|
| Ours  | {bg:#d4f7d4}1.2s{/} | 0.9s |
| Other | 2.8s  | 1.4s  |
: Task time in seconds {#tbl-speed}

::: theorem Convergence {#thm-conv}
If $|r| < 1$ then
$$ sum_(n=0)^oo r^n = 1 / (1 - r) $$ {#eq-geom}
:::

By @thm-conv and @eq-geom, the series converges.
```

## Using the editor

- Markers hide when the caret moves away; click or arrow into formatted text to edit its syntax.
- **Enter** continues lists, quotes, definitions and table rows; on an empty item it ends the list. **Shift+Enter** inserts a line break (`<br>` in a table cell).
- **Tab** / **Shift+Tab** indent and outdent list items.
- **⌘L** selects the caret's line (again, the next line too) and **⌘D** the word at the caret.
- **⌥↑** / **⌥↓** move the current line, or the selected lines, up or down: reorder list items, tasks and table rows (a table's header stays in place). **⌥⌘↑** / **⌥⌘↓** move the whole section around the caret, subsections included, past the one beside it.
- Drag selected text to move it, or hold **⌥** to copy it; a dragged word brings one of its spaces along. Text dragged in from another app lands where you drop it. A bold word, link or formula whose text you select and drag, cut or delete takes its hidden markers with it.
- Typing `(`, `[` or `{` adds its closer, which you can type over; with text selected it wraps the selection, and so do `*`, `_`, `` ` ``, `~`, `=` and `$` (twice for bold, strike or highlight). Backspace in an empty pair removes both. **Edit › Pair Brackets** turns this off.
- **⌘B / ⌘I / ⌘E / ⌘M / ⌘K** toggle bold, italic, code, math and links; **⌘U** underlines (`<u>`); **⌘⇧X** and **⌘⇧H** strike through and highlight; **Format › Subscript** and **Superscript** wrap the selection. **⌘⇧C** colors the selection, and **⌘\\** clears the styling it touches (or the caret is in), keeping links and formulas. **⌘1–6** set a heading level and **⌘0** clears it; **⌥⌘=** and **⌥⌘-** raise and lower it a step (a paragraph becomes Heading 6). **⌘⇧Q** quotes the selected lines, **⌘⇧]**, **⌘⇧[** and **⌘⌥X** make them a bulleted, numbered or task list (replacing another list's markers); pressed again, each takes its marker off.
- **⌘-click** opens a link, or goes to the heading a `#` link names; clicking a checkbox toggles the task. Pasting a URL over selected text links it.
- **⌘F** finds, **⌘⌥F** replaces, **⌘G** / **⌘⇧G** step through matches. **Aa** matches case, **W** whole words, and **.\*** takes a regular expression, with `$1` or `${name}` in the replacement for what a group matched (`Fig\. (\d+)` → `@fig-$1`).
- In a table, **Tab** / **⇧Tab** move between cells, Tab in the last cell or **Enter** in any row adds a row, and **⌘⌥T** lines up the columns. **Format › Table** also inserts and deletes rows and columns, keeping merged cells spanning, and aligns the caret's column left, center or right (choosing its alignment again takes it off).
- **⌘=** / **⌘-** zoom the text in and out; **⌘⇧0** returns to actual size.
- **Your own look:** a `custom.css` in rinee's data folder (`~/Library/Application Support/com.w3lt.rinee` on macOS, `%APPDATA%\com.w3lt.rinee` on Windows, `~/.local/share/com.w3lt.rinee` on Linux) is laid over rinee's styles, and read again whenever you come back to a window, as Typora's themes are (**View › Appearance › Custom CSS…** opens it, starting one if needed); the variables at the top of `styles.css` (`--fg`, `--bg`, `--accent`, `--font-text`, …) are the easiest to change.
- **View › Appearance** picks a light or dark look for every window, or follows the system's (the default).
- **⌘/** (View › Source Mode) shows the Markdown of the whole document, formulas and tables as their source, wherever the caret is; press it again to go back.
- **F8** (View › Focus Mode) fades everything but the paragraph you are writing; **F9** (Typewriter Mode) keeps the line you type at the middle of the window.
- rinee follows the system's accessibility settings: with **Increase Contrast** on, faint text and lines are drawn stronger, and with **Reduce Motion** on, Focus Mode dims without fading, and in Windows' **High Contrast** themes the picked item, toggles that are on and highlighted text keep showing.  Its own controls are labeled for screen readers, and an image's alt text (`![this text](…)`) is what a screen reader says for it in exported PDF, Word and HTML.
- Spelling is checked as you type (not in code, math or front matter); **View › Check Spelling** turns it off.
- **⌥⌘C** (Edit › Copy as Rich Text) copies the selection, or the whole document, as formatted text to paste into an email or a word processor, with the same numbers, citations and code colors as the PDF (a whole-document copy ends with the bibliography). Images come along; math is pasted as its source. **Edit › Copy as HTML Code** copies the same as HTML source, for a website or blog, with images at their own paths.
- Pasting formatted text, from a web page, an email or Google Docs, turns it into Markdown: headings, lists, definition lists, quotes, links, images, tables, code and emphasis, with underline and keys kept as `<u>` and `<kbd>`. Formulas from Wikipedia, MathJax or KaTeX pages become Typst math, and so does LaTeX in pasted text, such as an AI chat's `\( … \)` and `\[ … \]` (code is left alone). Inside a code block, math or a table it pastes as plain text, and so does code copied from a code editor. Copies from rinee paste back as their Markdown source. **⇧⌘V** (Edit › Paste as Plain Text) pastes just the text.
- **File › Export HTML…** saves the document as a single web page, formulas drawn. Image paths are rewritten to point from wherever you save it, and `toc: true` adds a linked table of contents as in the PDF.
- The **Insert** menu adds tables, math and code blocks, footnotes, callouts and theorem-like environments, with the caret placed inside. **Insert › Document Info** starts the file with a title, author and today's date.
- Typing a link's address (`[text](`) suggests the documents in this one's folder and below, and an image's (`![alt](`) the pictures there, written as the link needs them.
- **⌘⇧P** (File › Quick Open…) finds a document under the Files panel's folder, or this one's, by a few letters of its name or path: **↑/↓** pick, **Enter** opens it.
- **Comments:** `<!-- … -->`, on lines of its own or in a sentence, shows dimmed while you write and is left out of the PDF, HTML and Word (the Markdown export keeps it).
- **HTML tags** for styles Markdown has too (`<b>`, `<strong>`, `<i>`, `<em>`, `<s>`, `<del>`, `<mark>`, `<sub>`, `<sup>`) style their text as those do, everywhere; `<u>` and `<ins>` underline it, `<kbd>` draws a key, `<cite>`, `<dfn>` and `<var>` are italic as browsers set them, and `<code>`, `<tt>` and `<samp>` are code. Tags around text that browsers show as it is (`<span>`, `<small>`, `<abbr>`, `<font>` without a color, and the like) are hidden away from the caret, and a `<q>` is in quotation marks.
- **Emoji:** type `:` and a few letters of a GitHub shortcode (`:tada`) to pick from matching emoji; **Enter** puts the emoji itself in the text. A `:shortcode:` written out, as in files from GitHub, shows as its emoji (the code by the caret) and exports as one.
- **`[TOC]`** on a line of its own shows a table of contents there, kept up to date (click an entry to go to its heading), and becomes one in every export: the PDF's outline, the HTML and Markdown lists and Word's table of contents.
- **File › Rename…** renames the document in its folder (type a name without an extension to keep its own); unsaved changes stay unsaved, and Open Recent follows it.
- **⌘⌥⇧F** (Edit › Find in Folder…) finds text in every document under the Files panel's folder, or this one's: each line found is listed with its document and line number, and **Enter** opens it with the text selected. With nothing selected it shows the last search again.
- **⌘⇧F**, or the sidebar button at the left of the status bar, shows the Files panel: the folders and documents in this one's folder (click a folder to open it), to switch between documents; right-click one to open it in a new window, rename it or show it in Finder, or a folder to make a new document in it; **+ New Document** at its foot makes an untitled one there and opens it to be named (unsaved changes are asked about first; a document open in another window comes forward). From the keyboard (**⌥⇧Tab** from the document reaches it), **↑/↓**, **Home** and **End** move through it, **→/←** open and close a folder, and **Enter** opens a document.
- **⌘⇧O** shows the outline; drag an entry to move its section, or move through it with **↑/↓** and **Enter**. Drag a sidebar's edge to widen or narrow it (double-click the edge for the usual width), or all the way left to hide it; the width is kept for next time. Sections, figures, tables and equations are numbered as in the PDF, and references read as what they point to ("Table 2"). A reference to a missing label is underlined in red. Typing **@** suggests the document's labels, and its bibliography's keys: **↑/↓** pick, **Enter** or **Tab** takes one.
- **Diagrams:** a ```` ```mermaid ```` code block draws its diagram (flowcharts, sequence, class, state and ER diagrams, pie and Gantt charts, mind maps and more) once the caret leaves it; one that can't be drawn is underlined, the reason its tooltip. **Insert › Diagram** starts one. The PDF (and Print), HTML and Word exports draw it too.
- Typing a language after a code fence (```` ```ru ````) suggests the ones rinee highlights.
- Code blocks are highlighted for Rust, Python, JavaScript/TypeScript, C-family languages, Go, Java, shell, SQL, R, MATLAB/Octave, Julia, JSON, Mermaid, YAML and TOML, in the editor and in HTML and rich copies.
- Paste a screenshot, drop image files or use **Insert › Image…** (⇧⌘I) to add figures. They are stored in an `assets` folder next to the document (files already beside it are linked in place). Dropping a Markdown file opens it.
- **⌘P** prints the document as its PDF, so the pages match the export.
- **File › Export Markdown…** saves the document as Markdown other tools read, such as GitHub: highlights, colors, sub- and superscripts become HTML tags, callouts GitHub alerts, theorems numbered quotes, references their text ("Figure 1"), captions numbered lines, and notes written in place footnotes; `toc: true` writes a linked contents list after the front matter. Formulas become LaTeX as GitHub reads it (inline as ``$`…`$``, displayed as `math` code blocks, numbered with `\tag`); one using something the conversion doesn't know stays in Typst's syntax.
- **File › Export Typst…** saves the Typst source the PDF is made from, to carry on in Typst; save it beside the document so its images and bibliography are found.
- **⌘⇧E** exports to PDF; **⌘⌥E** exports again to the same file without asking. An image the PDF can't use (missing, not a picture, or on the web) is drawn as a red placeholder naming it, and the export says which.
- **File › Export Image…** saves the document as one tall PNG, laid out as the PDF is (a page break starts a new stretch).
- **File › Export Word…** saves a `.docx` with Word's own heading, list, quote, caption and footnote styles, so its navigation pane and table of contents work (`toc: true` puts one after the title, its entries linked; Word adds the page numbers when you update it; pages are numbered at the foot, as in the PDF): numbering, references, theorems and callouts, tables (merged and shaded cells included), links to pages and to headings, and footnotes come through. Formulas become Word equations you can edit (numbered ones keep their number at the margin); PNG, JPEG and GIF images from the document's folder are embedded at their set width (SVG, WebP and web images are written as their alt text).
- Saving or exporting a document that has no file yet offers its `title`, or else its first heading, as the file name.
- New documents are saved as `.rin` files: Markdown with rinee's extensions (colors, callouts, labels, …), which other Markdown tools don't read. `.md`, `.markdown` and `.txt` files open as before and keep their extension when saved.
- **File › Auto Save** saves a document that already has a file after each pause in typing. It is off until you turn it on.
- Unsaved work is kept aside as you type. If rinee closes without saving, it offers to restore that work at the next launch.
- If another program changes the open file, rinee reloads it when there are no unsaved changes. Otherwise saving asks before replacing the other version.
- Documents up to 20 MB open; a larger file (a log, a data dump) is refused with its size rather than hanging the editor. Files saved in older encodings (Windows-1252, or UTF-16 with a byte order mark) open too; rinee saves them as UTF-8. A file whose lines end Windows-style (`\r\n`) keeps them when saved, and one starting with a UTF-8 byte order mark keeps the mark, so editing it doesn't change every line.
- **File › Show in Finder** shows the document's file in its folder; **File › Revert to Saved** drops the unsaved changes, after asking.
- **File › Open Recent** lists the last ten documents. The window reopens at its last size and position.
- **⌘⇧N** (File › New Window) opens another window. A file you open (File › Open, Open Recent, from Finder, or dropped on the window) goes into the current window only while it holds a blank untitled document; otherwise it gets a window of its own, and a file that is already open brings its window forward. Each window keeps its own unsaved work, and Quit asks about each.

## Building

Requirements: Rust (stable), the `wasm32-unknown-unknown` target, and
[Trunk](https://trunkrs.dev).

```sh
rustup target add wasm32-unknown-unknown
cargo install trunk tauri-cli

cargo tauri dev        # run the app
cargo tauri build      # build an installable bundle
```

Without the Tauri CLI, run `trunk serve` in one terminal and
`cargo run -p rinee` in another.

Export from the command line:

```sh
cargo run --release -p rinee-pdf --example export -- report.md report.pdf
```

## Layout

| Crate | Role |
|---|---|
| `rinee-core` | Parser, editing operations, live-view renderer, Typst export. Pure Rust, no I/O. |
| `rinee-pdf` | Compiles to PDF and renders formulas to SVG with Typst; fonts are embedded. |
| `rinee-ui` (root) | The editing surface: a Leptos app compiled to WebAssembly. |
| `src-tauri` | The desktop app: files, menus, dialogs, export. |

## Tests

```sh
cargo test --workspace --exclude rinee-ui   # parser, renderer, export, IPC
trunk build && node e2e/run.mjs             # the editor in headless Chrome
```

The end-to-end tests need Node 22+ and Chrome; set `CHROME` to its path if it
isn't in the default location.

## License

MIT ([LICENSE-MIT](LICENSE-MIT)) or Apache-2.0 ([LICENSE-APACHE](LICENSE-APACHE)), at your option.
