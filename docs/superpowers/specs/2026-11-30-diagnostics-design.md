# Diagnostics: no silent errors

Status: agreed in conversation on 2026-11-30 (option C); the calls marked
*(call)* were made while building and are open to review.

## Why

Rin is strict: one way to write each construct and nothing implicit. Today
rinee hides many mistakes instead: a formula with an error is printed as
written, `fontsize: 50pt` quietly becomes 11 pt, `@nolabel` is only shaded
in the editor, an unclosed code fence runs to the end of the document. The
author never learns their PDF is not what they wrote. Citations, the next
language feature, will add more rules of this kind, so the mechanism comes
first.

## Policy (the maintainer's words, summarized)

- Eliminate silent *errors*, not editor *fallbacks*. The editor keeps its
  best-effort rendering (default font size, raw formula source, the image's
  path, the unresolved reference as written) and reports a diagnostic
  alongside.
- The compiler recovers wherever it can and returns a tree together with
  its diagnostics.
- A **warning** is reported; the PDF is still exported.
- An **error** is reported; the PDF is not exported (nor printed).
- A valid default is not an error. An explicitly written invalid value is.
- One diagnostics type serves every stage: parsing, semantic checks,
  resource resolution and PDF lowering. Each stage reports what it is
  responsible for. It applies to the whole language, math included, and to
  every future construct.

## Non-goals

- Citations (designed separately; they build on this).
- Changing what the language means: constructs the specification defines
  as text stay text (`2 * 3`, `{hello}`, `_`, an unmatched `**`)
  *(call: the spec says style markers open before text and close after it;
  an unmatched one is text by that rule, not a mistake)*.
- A full problems panel. The editor gets a count and a way to step through.

## Design

### The type (rinc)

`rinc::Diagnostic { severity: Severity, span: Range<usize>, message,
help: Option<String> }`, `Severity::{Error, Warning}`. Spans are byte
ranges of the document's source. Math's own `Diagnostic` moves here; math
reports spans relative to the formula and the document parser shifts them.
rinc stays zero-dependency.

### Who reports what

| Stage | Where | Reports |
|---|---|---|
| Parsing | `rinc::parse` → `Document::diagnostics` | malformed blocks, front matter syntax, labels, math syntax and math warnings |
| Semantic checks | `rinee_core::check(&Document)` | references, footnotes, duplicate labels, `#anchor` links, front matter values, image attributes |
| Resources | the host's resource layer (PDF export, editor image loading) | missing or unreadable images, remote images in a PDF, fonts |
| PDF lowering | `rinee_core::pdf` | anything only lowering can know: formulas the typesetter can't set yet, characters no font has |

`rinee_core::check` returns the parse diagnostics plus its own, sorted by
position. The editor and the export both call it, so they agree.

### Export

`pdf::to_pdf_with` returns `Result<Exported { pdf, warnings }, Vec<Diagnostic>>`.
It runs `check`, then lowering with the resources. Any error → `Err` with
all errors; no file is written. The Tauri `export_pdf`/`print_pdf`
commands already return warnings or errors as strings; they now format each
diagnostic as `line N: message (help)`. The existing flash message shows
them.

### Editor

- The fallbacks stay exactly as they are.
- The status bar shows the count ("2 errors, 1 warning") when there are
  any. Clicking it moves the caret to the next diagnostic after the caret
  and shows its message in the status message *(call: smallest UI that
  reaches every diagnostic, front matter included)*.
- The existing inline marks (math error, missing image, missing reference,
  missing footnote, broken `#` link) take their text from the diagnostic.
- Image errors come from the host asynchronously, as now, and are added to
  the count.

## The silent errors to address

Parsing (rinc):
- code block, `:::` container or `$$` math never closed (error);
- `::: kind` with an unknown kind; a `:::` that closes nothing (error);
- a `$$` closing line with text after it other than `{#label}` (error);
- a table row of another width than the header (error; today it ends the
  table);
- a `{#label}` that isn't a valid label, such as `{#a b}` (error);
- a `$` that opens inline math and never closes (error; help: `\$`);
- front matter: a line that isn't `key: value`, a key written twice
  (error);
- math syntax errors (error) and needless groups (warning), now part of
  the document's diagnostics.

Semantic (rinee-core):
- `@label` matching no label (error); the unused `bibliography` front matter
  key and the "citation" reading of `@key` are removed (citations will be
  redesigned; pre-release policy);
- a label defined twice (error);
- `[^id]` with no definition, a footnote defined twice (error); a footnote
  defined but never referenced (warning);
- `[text](#anchor)` naming no heading (error);
- front matter: an unknown key (error); invalid `fontsize` (a number of
  points from 6 to 24, `pt` optional), `paper`, `toc`, `numbering`
  (error). `toc` and `numbering` take `true` or `false` only *(call: today
  `yes`, `on`, `1` also work: several spellings for one value)*. `lang`
  that rinee has no words for: warning, English words are used;
- image attributes: an unknown key, an invalid `width`/`height` (error);
- a formula the typesetter can't set yet (error; the editor shows its
  source);
- a character none of the document's fonts has (warning; it prints as a
  box).

*(call, PR 10)* Both of these are reported where the PDF is made, not in
`check`: typesetting every formula again cost ~10 ms per keystroke on a
document of 1600 formulas, and font coverage would link every font,
the CJK one included, into the editor's WebAssembly. rinpdf reports the
characters it drew as a box, and the export points each at its first
place in the source.

Resources:
- an image file that is missing, unreadable, or neither PNG nor JPEG
  (error); a remote image in a PDF (error: it isn't fetched).

## PR plan

Each PR builds, passes CI, and adds one capability. They are stacked:
merge bottom-up, retargeting each to `main` after the one below lands.

1. `diag-type` — the shared `rinc::Diagnostic`; math uses it. Refactor.
2. `diag-doc` — `Document::diagnostics`; math diagnostics in document
   coordinates; `rinee_core::check`.
3. `diag-export` — export and print fail on errors and report warnings.
4. `diag-editor` — editor status count and stepping through diagnostics.
5. `diag-refs` — references, labels, footnotes, anchors; drop
   `bibliography`.
6. `diag-front-matter` — front matter syntax and values.
7. `diag-images` — image attributes and image resources.
8. `diag-blocks` — unclosed and malformed blocks, tables, labels.
9. `diag-inline-math` — unclosed `$`.
10. `diag-typeset` — formulas the typesetter can't set; missing glyphs.

## Left to the builder

Exact message wording (short, says what to write instead, like math's
existing messages), test layout, and where each check lives within its
crate.
