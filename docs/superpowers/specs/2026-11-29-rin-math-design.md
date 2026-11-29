# Rin math: implementation design

The syntax is defined in `rinc/spec/math.md`. This document covers how it
is built: where the code lives, how it reaches the renderers, and how
existing documents move over.

## Intent

Rin had borrowed Typst's math syntax. Rin math replaces it with a syntax of
its own: one that reads like the result, has one way to write each
construct, and whose structure never depends on whitespace. It is also the
first step toward rinee's own PDF engine: once math has a renderer-neutral
tree, any backend (Typst today, rinee's own later) lowers from it.

## Goals, non-goals, anti-goals

- **Goals:** a zero-dependency parser in `rinc` producing a tree and
  diagnostics with source spans. The spec's examples run as regression
  tests. Export, print, preview and Word export keep working through Typst.
  The shipped documents and the LaTeX paste conversion are moved to Rin math.
- **Non-goals:** rinee's own math layout or PDF engine; editor features
  built on the tree (completion of `@` names, quick fixes); a converter
  from Typst math for user files.
- **Anti-goals:** a tree shaped around Typst (or any backend); rinc
  depending on rinee-core or the editor; a second accepted spelling for
  any construct.

## Approaches considered

1. **Parse math inside `rinc::parse`, storing the tree in the document.**
   Every consumer gets a tree for free. But the document model in rinee-core
   (and the editor, which edits formulas as text) would have to carry trees
   and diagnostics through every node, for a change that only the renderers
   need.
2. **A separate `rinc::math` front end, called where math is rendered
   (chosen).** The document keeps a formula's source text, as now. Consumers
   that render call `rinc::math::parse` and lower the tree. rinc's document
   parser is untouched, the editor keeps editing text, and each backend owns
   its own lowering.
3. **Convert Rin math to Typst text in `rinee-core::rin`, at load time.** It
   is the smallest change, but the document would then hold Typst, the
   editor would show a different string from the source, and diagnostics
   would point at generated text.

## Design

### rinc (`rinc/src/math/`)

- `library.rs`: the named symbols, operators and structures, each with the
  name as written, the text it draws (a Unicode string) and its class
  (ordinary, function, sum, product, relation, arrow, large, limit,
  structure). The ASCII operators are entries too (`<=` draws ≤). A backend
  lowers from these classes and texts, never from Typst names.
- `lexer.rs`: tokens with byte spans. Whitespace is dropped. A line break
  becomes a token only outside brackets, so arguments can span lines. Lexing
  errors (non-ASCII outside text, `&`, bad escapes, unclosed text) are
  diagnostics. The token after them is still produced, so parsing continues.
- `parser.rs`: recursive descent following the spec's precedence table.
  Each level parses its operands from the level above. The rules that need
  care:
  - a chain stops before a differential (unless it starts with one) and
    before a large operator;
  - a limit operator with no script followed by `(` is an atom;
  - a script operand is one atom, a signed atom, or a lone sign or `*`;
  - a second `/` after a fraction is reported, and the source is used to
    write the suggested grouping.

  After a clean parse, each `@(…)` is checked by parsing the source with
  its delimiters blanked out and comparing structures, groups ignored. An
  identical structure means the group changes nothing, so it gets a warning.
- `ast.rs`: `Formula { lines }`, `Line { expr, continues }`,
  `Expr { kind, span }`. The kinds are atoms, `Juxt`, `Frac`, `Scripts`,
  `Postfix`, `Signed`, `Lone`, `Group`, `Fenced`, `Call`, `Differential`,
  `Large` and `Infix` (one precedence row's operators in a line, with an
  optional first operand for continued lines). Operators and symbols point
  at their library entry.
- `mod.rs`: `parse(src, Mode) -> Parsed { formula, diagnostics }`, where
  `Diagnostic { severity, span, message, help }`. Also `Formula::shape()`,
  the S-expression the spec's tests are written in.
- `rinc/tests/math_spec.rs` reads the test-case block of the spec and checks
  every line, so the spec and the tests cannot drift apart.

### Lowering to Typst (`rinee-core/src/math.rs`)

`to_typst(src, display) -> Result<String, Vec<Diagnostic>>`. The output
leaves nothing to Typst's own precedence: fractions are `frac(…)`, scripts
are `attach(…)`, roots and matrices are their functions, and atoms are
separated by spaces. Symbols are written as their Unicode text. Commas in
content are escaped (`\,`) so they never split function arguments.
Mismatched brackets use `lr` with escaped delimiters, and differentials use
`dif`. A display formula's lines are joined with `\`. When any line
continues another, `&` goes before the first relation of each line.

The document model keeps the Rin source. Lowering happens where math meets
Typst:

- `typst.rs` (PDF, PNG, print, Typst source export);
- `rinee-pdf`'s `math_svg` and `math_mathml` (the preview, Word export, HTML
  export), which now take Rin math and report its errors as their failure
  message, which the preview already shows on the formula;
- a check before compiling an export, which turns a formula's errors into
  export diagnostics with document line numbers, and its warnings into
  warnings.

### Lowering to LaTeX (Markdown export)

`to_latex.rs` read Typst math. It is replaced by a lowering of the Rin tree
to LaTeX (`\frac`, `^{}`, `\sqrt`, `\left…\right`, `\operatorname`),
writing symbols as Unicode, which MathJax and KaTeX accept.

### Migration

- **Shipped documents:** the guide, the starters and the README are
  rewritten in Rin math, the same way PR #2 rewrote them in Rin.
- **Format › Convert LaTeX Math** now writes Rin math. `latex.rs` emits Rin,
  grouping generously with `@(…)`, then drops every group the parser
  reports as changing nothing.
- **Tests** that hold Typst math move to Rin math.
- **User documents:** Rin itself was introduced on 2026-11-29, so there are
  no user documents in Rin math's predecessor to convert. A formula still in
  Typst syntax shows its error in the preview, and export reports it with
  its line.

## Left to the builder

The exact wording of diagnostics not fixed by the spec; the internal
recovery after an error (one error per formula is enough to be useful); and
which Typst function names stand in for library entries, provided every
entry compiles (a rinee-pdf test compiles them all).
