---
title: Tables
description: Rows and cells, headers, alignment, merged cells, CSV files and captions.
sidebar:
  order: 6
---

A table starts with `@table(…)` at the start of a line, holds its rows, a
`@header(…)` first and then a `@row(…)` each, and ends with `@end(table)`:

```rin
@table()
@header(Tool; Word; Excel)
@row(Ours; 1.2s; 0.9s)
@row(Other; 2.8s; 1.4s)
@end(table)
```

Each row starts a line of its own. Blank lines between them are fine.

## The table

What `@table(…)` takes is optional, in any order, each `key=value`:

| Argument | What it is |
|---|---|
| `caption` | the text above the table: a string, `"…"`, or `@format(…)` for text with markup |
| `align` | how each column aligns: `left`, `center` or `right`, as in `align=[left, right]` |

`align` has one word for each column. Without it, every column is left.

## Cells

`;` separates a row's cells, which hold text with its formatting, formulas,
links, references and footnotes. Every row has as many cells as the header;
an empty one needs its `;` too:

```rin
@table(align=[left, right, left])
@header(Language; Memory; Notes)
@row(Rust; 4 MB; compiled, *fast*)
@row(Go;; not measured)
@end(table)
```

A `;` in parentheses, code, a formula, a command or a link's address belongs
to it and ends no cell. Anywhere else in a cell, write `\;` for one: in bold,
colored or linked text too.

A `)` ends the row, so parentheses in a cell come in pairs; write `\(` or
`\)` for [one without its pair](../escaping/#parentheses).

A row may take several lines. A line break in it is a space, so a long cell
can be written as a paragraph is:

```rin
@table()
@header(Method; What it does)
@row(
  Sampling;
  Reads one record in a hundred,
  and estimates the rest.
)
@end(table)
```

Formatting ends on the line it starts, as in a paragraph.

## Headers

A table starts with a `@header(…)`. There may be several, one after the
other; none comes after a `@row(…)`. In the PDF, a table that goes on to
another page repeats its header there, unless the header is over half the
page.

## Merged cells

A cell holding only `<` joins the cell on its left; one holding only `^`
joins the cell above:

```rin
@table()
@header(Quarter; Sales; <)
@header(^; 2025; 2026)
@row(Q1; 120; 140)
@row(Q2; 130; <)
@end(table)
```

Merged cells form a rectangle, in the header or in the rows, not across both:
write `<` or `^` in each cell of it but the first. They take the alignment of
their first column. For a cell of only that character, write `\<` or `\^`.

## Tables from a CSV file

A table can draw the rows of a CSV file beside the document. Its path comes
first; it has no rows of its own, and no `@end(table)`:

```rin nocheck
@table("data/sales.csv", caption="Sales by month") {#tbl-sales}
```

The file's first row is the header. `columns` picks the columns to draw, in
order, by their names in it, and `align` then has one word for each:

```rin nocheck
@table("data/sales.csv", columns=["month", "revenue"], align=[left, right])
```

A name is written as the file has it, spaces and capitals too, and is that of
one column.

- Cells are text as it is: `**`, `<` and `@` in the file mean nothing.
- The file is [as a chart's](../charts/#the-data-file): commas between columns, in
  the document's folder or a folder under it. It is read again when rinee's
  window comes back to the front.
- A table draws at most 20,000 cells of a file, the header's included, and a
  document's tables at most 100,000 of all their files, holding 1 MiB of text.
  Nothing is cut short: a table past that is an error.

[Edit Source](../../editor/tables/#the-source) shows a drawn table's arguments.
Typing its path suggests the CSV files near the document. The
words in the file aren't counted, nor found by a search.

## Captions and labels

A caption is set above the table and numbers it. A [label](../references/)
goes after the closing `)` of `@table(…)`, and lets the text refer to it:

```rin
@table(caption="Task time in seconds", align=[left, right]) {#tbl-speed}
@header(Tool; Time)
@row(Ours; 1.2s)
@row(Other; 2.8s)
@end(table)

@ref(tbl-speed) shows the times.
```

As a [figure's](../figures/#caption), a caption in quotes is taken as
written; `caption=@format(…)` holds text with markup, references, citations
and footnotes. A footnote in it is numbered before those of the cells.

## In the PDF

Columns take the width their content needs, as far as the page has room;
then long words break. Columns that can't fit are an error when exporting. A
row stays on one page if it can. One taller than a page goes on, cell by
cell, on the next. Footnotes in cells are at the foot of the page their line is
on.
