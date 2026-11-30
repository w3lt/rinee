---
title: Rin guide
toc: true
---

# Writing {#sec-writing}

Formatting shows as you type; its marks come back when the caret is near.
Write **bold**, *italic*, `code`, ~~struck~~ and ==highlighted== text,
subscripts and superscripts such as H~2~O and 12 m^2^ (no spaces inside), or a
[link](https://typst.app "Typst's site") (⌘-click opens it; its title shows on
hover). An address in angle brackets, like <https://typst.app> or
<you@example.com>, links to itself. A link to `#` and a heading's
label or words goes to that heading: [math](#sec-math), [tables](#tables-and-figures);
typing `](#` suggests them.

Color text with {red}a name{/} or {#2563eb}a hex code{/}, and shade it
with {bg:yellow}bg:{/}.

- Lists continue when you press Enter
  - Tab indents, Shift+Tab outdents
- [x] Tasks toggle with a click
- [ ] ⌥↑ and ⌥↓ move lines; ⌥⌘↑ and ⌥⌘↓ move sections

> Quotes start with `>`.

# Math {#sec-math}

Formulas read the way they look: `x^2` is $x^2$, `a/b` is $a/b$ and
`@sqrt(x)` is $@sqrt(x)$. Names start with `@`, as in $@alpha + @beta$, and
`@(…)` groups without being drawn: $e^@(i@pi) = -1$. Pasted LaTeX, like
`\frac{a}{b}`, turns into Rin math with **Format › Convert LaTeX Math**. A
labeled block is numbered:

$$
@sum_@(n=0)^@infinity r^n = 1/@(1 - r)
$$ {#eq-geom}

@eq-geom holds when $@abs(r) < 1$.

# Tables and figures {#sec-tables}

| Tool  | Word | Excel |
|-------|-----:|------:|
| Ours  | {bg:#d4f7d4}1.2s{/} | 0.9s |
| Other | 2.8s | 1.4s |
: Task time in seconds {#tbl-speed}

`--:` under a header aligns its column right, and `:-:` centers it. In a table, Tab moves to
the next cell, Enter adds a row and ⌥⌘T lines the columns up. A cell holding
only `<` joins the cell on its left; one holding only `^` joins the one above.

An image alone in a paragraph is a numbered figure; paste or drop one, or
use Insert › Image:

```rin
![Throughput by tool](assets/chart.png){width=60% #fig-chart}
```

# Structure {#sec-structure}

Label a heading, table, figure or equation with `{#label}`, then refer to it
with `@label`: @sec-math, @tbl-speed. Typing `@` suggests labels
and bibliography keys.

::: tip Callouts
`::: note`, `tip`, `warning`, `important` and `caution` boxes take an optional title.
:::

::: theorem Geometric series {#thm-geom}
For $@abs(r) < 1$, the series in @eq-geom converges.
:::

::: proof
Its partial sums are $@(1 - r^@(n+1))/@(1 - r)$.
:::

@thm-geom is numbered; so are lemmas, definitions and examples.

Glossary
: A definition list: a term on its own line, then `: ` and what it means.
: A term can have more than one.

Footnotes go anywhere[^where].

[^where]: Like this one, written as `[^where]` and `[^where]: …`.

# The document {#sec-document}

Front matter between `---` lines sets `title`, `subtitle`, `author`,
`date`, `toc`, `numbering`, `paper`, `lang`, `font` and `fontsize`. With
`bibliography: refs.bib`, an `@key` matching no label names an entry of
that file; the PDF writes it as `@key` for now.

`\newpage` on a line of its own starts a new page in the PDF and Word
file, as here:

\newpage

```rust
fn main() {
    println!("Code blocks are highlighted.");
}
```

⇧⌘E exports to PDF, ⌥⌘C copies as rich text for mail, ⌘/ shows all the
Rin source at once, and the Insert menu adds tables, math, callouts and more.
