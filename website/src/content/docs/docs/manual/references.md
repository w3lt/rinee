---
title: Labels and references
description: Labeling headings, tables, figures, equations and environments, and referring to them.
sidebar:
  order: 10
---

A label names something so the text can refer to it. It is `{#` and a name,
then `}`: `{#tbl-speed}`. A reference is `@ref(` and the label, then `)`,
and reads as what it points to: “Table 1”, “Equation 2”, “Section 3”.

| What | Where its label goes |
|---|---|
| A heading | after its title: `# Results {#sec-results}` |
| A table | after its opener: `@table(caption="Task time") {#tbl-speed}` |
| A figure | after its closing `)`: `@img("chart.png") {#fig-chart}` |
| A formula | after its opener: `@math() {#eq-geom}` |
| A theorem, lemma, definition or example | after its opener: `@callout(theorem) {#thm-conv}` |

```rin
# Results {#sec-results}

@table(caption="Task time", align=[left, right]) {#tbl-speed}
@header(Tool; Time)
@row(Ours; 1.2s)
@end(table)

@math() {#eq-time}
t = d/v
@end(math)

@ref(tbl-speed) lists the times, which follow @ref(eq-time).
See @ref(sec-results).
```

The names are yours to choose. Prefixes such as `sec-`, `tbl-`, `fig-` and
`eq-` aren't needed, but keep labels easy to tell apart.

## Numbers

Each kind is numbered in order: figures; tables with a caption or a label;
equations with a label; and theorems, lemmas, definitions and examples. An
unlabeled formula and a table with neither caption nor label have no number.
Headings are numbered only with [`numbering: true`](../front-matter/), and a
reference to an unnumbered heading reads as its title. The editor numbers
everything as the PDF does.

## Mistakes

- A reference to a label that doesn't exist is an error, underlined in red.
- Two things with the same label is an error.
- Any other `@name` in text is an error. To write an at sign, write `\@`;
  an address such as `<team@example.org>` is fine.

Typing `@ref(` in the editor suggests the document's labels.
