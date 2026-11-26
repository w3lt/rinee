# rinee — design

## Intent

rinee is a free, open-source, lightweight desktop editor for an extended
Markdown dialect ("rinee Markdown"). Writing feels like Typora: formatting is
rendered live where you type, and raw syntax appears only around the cursor.
The main output is a beautiful PDF of Typst quality, without the author ever
writing Typst.

Why: Typora is closed-source and paid; Obsidian is heavy for editing one file;
Typst makes great PDFs but has no live, in-place editing; plain Markdown is
too poor to typeset reports well.

Target documents: technical reports (benchmarks, tool comparisons), proposals
for a manager, mathematical documents.

## Goals

- Open any single `.md` file directly, edit it live, save it as plain text.
- Live rendering with syntax revealed only in the block under the cursor.
- An editing engine written from scratch (cursor/selection mapping, edits,
  undo/redo, IME), a parser written from scratch for the dialect.
- Export to PDF through the Typst compiler, used as a library.
- Fast startup, small binary, no lag while typing.

## Non-goals (for now)

- Vaults, plugins, sync, multi-file workspaces.
- Charts from data, citations/bibliography, custom page layouts.

## Anti-goals

- Anything that makes rinee heavy: slow startup, big install, typing lag.
- Showing Typst code to the user.
- Rendering arbitrary HTML or running scripts from a document.

## The dialect

CommonMark-style base plus:

| Feature | Syntax |
|---|---|
| Front matter | `---` YAML-ish `key: value` lines `---` (title, author, date, theme, toc) |
| Color | `{red}text{/}`, `{#e33}…{/}`, `{#e03e3e}…{/}`, `{rgb(224,62,62)}…{/}` |
| Highlight | `{bg:yellow}text{/}` (same color forms) |
| Strike / highlight | `~~text~~`, `==text==` |
| Math | `$inline$`, `$$ display $$` blocks (Typst math syntax) |
| Labels / refs | `{#label}` at end of heading, caption or `$$` block; `@label` to reference |
| Tables | pipe tables with alignment; `: caption {#tbl-x}` line after the table |
| Figures | `![caption](path){width=60%}` on its own line, optional `{#fig-x}` |
| Containers | `::: kind` … `:::` where kind ∈ note, tip, warning, important, theorem, lemma, definition, proof, example |
| Footnotes | `[^id]` and `[^id]: text` |
| Code | fenced blocks with language |

Text that is not a valid color tag (e.g. `{hello}`) stays literal; `\{` escapes.
Nothing inside code spans or code blocks is interpreted.

## Architecture

```
rinee-core (pure Rust, native tests)
  text      – document buffer, edits, selection, undo/redo history
  parse     – blocks → inlines, every node carries its source byte range
  typst     – AST → Typst source
src (Leptos/WASM frontend)
  render    – AST → DOM; every text run tagged with its source offset
  editor    – contenteditable surface; beforeinput intercepted and applied to
              the core buffer; DOM selection ↔ source offset mapping
src-tauri
  commands  – open/save files, export PDF (typst crate)
```

Live reveal: syntax markers are always in the DOM as `.md-syntax` spans; CSS
hides them except inside the block that contains the caret. This keeps the
DOM ↔ source mapping one-to-one.

## Approaches considered for the editor surface

1. contenteditable, every input intercepted and replayed through the model,
   DOM re-rendered from the model (chosen: native caret, selection, IME and
   accessibility; the model stays the single source of truth).
2. Hidden textarea plus self-drawn caret and selection (full control, but
   caret geometry, IME placement and accessibility all become our problem).
3. Embedding a JS editor (rejected: the user wants the engine from scratch).

## Left to the builder

Theme details, exact keyboard map, PDF typography defaults.
