---
title: Errors and warnings
description: What the red underline and the status bar's count mean, and why a document with errors won't export.
---

rinee checks the document as you write. It doesn't guess what a mistake
meant: it points at it, says what is wrong, and often what to write instead.

## Seeing them

- What is wrong is **underlined in red**. Hover over it to read why.
- The **status bar** counts the errors and warnings, such as “2 errors · 1
  warning”. Click the count to select the next one and see what is wrong.
- A formula with an error stays as its source, underlined, instead of
  rendering.

## Errors and warnings

An **error** is something the PDF can't be made with: a reference to a label
that doesn't exist, a formula that doesn't parse, an image the PDF can't
draw. A document with errors isn't exported or printed: rinee selects the
first error and says what is wrong, with how many more there are. Click the
status bar's count to go through the rest. A few errors are found only as
the PDF is made, such as an image file that is missing or a font that can't
be read; rinee lists those together in a message.

A **warning** is something likely to be a mistake that still leaves a PDF to
make: a source nothing cites, a group in a formula that changes nothing. The
export makes the PDF, then says how many warnings there were and what they
are.

## Common ones

| Message | What to do |
|---|---|
| nothing is labeled `x` | Check the name in `@ref(x)`, or add `{#x}` to what it should point to. |
| there is no command `@x` | Write `\@` for an at sign, or `@ref(x)` for a reference. |
| no heading is labeled or titled `#x` | A `[text](#x)` link names no heading: fix it, or the heading. |
| `x` labels something else already | Give each label its own name. |
| there is no footnote `[^x]` | Write the note, `[^x]: …`, or remove the reference. |
| no source is declared as `x` | Declare it with [`@source`](../manual/citations/), or fix the id. |
| the cited sources are listed nowhere | Add `@references()` where the list should go. |
| nothing cites the source `x` | Cite it, or remove its declaration. |
| there is no front matter key `x` | See the [keys](../manual/front-matter/#keys). |
| Rin writes an image as `@img(…)`, on a line of its own | Write the [figure](../manual/figures/) as `@img("path", caption="text")`, or `\!` for an exclamation mark before a link. |
| `@img(…)` is a block of its own | Start a line with it, where the figure goes. |
| `@title(` isn't closed on its line | End it with `)`. A `(` in its text needs a `)` of its own, or is [written `\(`](../manual/escaping/#parentheses). |
| `@callout(…)` isn't closed | Write `@end(callout)` on a line of its own after it, or look for a block in it left open, such as a code block without `@end(code)`. |
| a caption holds text | Write the caption, or leave `caption` out for none. |
| `width=…` isn't a size | Write a number and a unit, as `width="60%"` or `height="5cm"`. |
| rinee doesn't fetch images from the web | Save the image beside the document and give its path. |
| a chart holds its series, one a line | Write `@bar("column")`, `@line("column")`, `@scatter("column")` or `@pie("column")` on lines of their own, and end the [chart](../manual/charts/) with `@end(chart)`. |
| a table holds its rows, each a `@header(…)` or `@row(…)` | Write each row as `@row(a; b)` on a line of its own, and end the [table](../manual/tables/) with `@end(table)`. |
| this row has 3 cells; the table has 2 | Write a cell for each of the header's, an empty one too. A `;` in a cell's text is [written `\;`](../manual/tables/#cells). |
| a table with a file has no `@end(table)` | Remove it: a table that [draws a file](../manual/tables/#tables-from-a-csv-file) ends with its arguments. |
| `@row(` isn't closed | End it with `)`. A `(` in a cell needs a `)` of its own, or is [written `\(`](../manual/escaping/#parentheses). |
| these merged cells don't form a rectangle | Mark each cell of the [merged ones](../manual/tables/#merged-cells) with `<` or `^`. |
| the columns need 612 pt; the page has 470 pt | Said on export: use fewer columns, or shorter words. |
| `s.csv` has no column `x` | Name a column as the file's first line does. |
| a plot holds its functions, one a line | Write `f(x) = …` on lines of their own, and end the [plot](../manual/plots/) with `@end(plot)`. |
| `y` isn't defined | In a plot, a function uses `x`, `@pi`, `@e` and the functions defined above it. |
| this plot may take the document's plots past 1,000,000,000 operations to draw | Draw fewer functions, or simpler ones, in the document's [plots](../manual/plots/). |
| write symbols by name | In math, write `@alpha` for α, `<=` for ≤. |
| chained fractions need grouping | Write `@(a/b)/c`. |

## Found when exporting

A few problems show only when the PDF is made, since they depend on files
and fonts rather than on the text:

- an image that is missing or can't be read;
- a chart's or a table's data file that is missing or can't be read (the editor shows
  this too, and what is wrong with the data in it);
- a front matter `font` that isn't found, can't be embedded, or lacks a face
  the document uses;
- a character no font has, which the PDF shows as a box (a warning);
- a plot's function with no real value at any x sampled, or none in its
  y range (warnings; the editor shows these too);
- a formula the PDF can't typeset yet.
