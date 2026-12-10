---
title: Charts
description: Bar, line and pie charts of a CSV file's data, as numbered figures.
sidebar:
  order: 8
---

A chart draws the columns of a CSV file beside the document. It is a
figure: numbered with the images, its caption under it, and referred to as
they are. It starts with `@chart(…)` at the start of a line, holds one
series a line, and ends with `@end(chart)`:

```rin
@chart("data/sales.csv", x="month", caption="Sales by month") {#fig-sales}
@bar("revenue", label="Revenue")
@line("target", label="Target")
@end(chart)

As @ref(fig-sales) shows, sales passed the target in May.
```

with `data/sales.csv` holding:

```text
month,revenue,target
Mar,120,140
Apr,135,140
May,162,150
```

## The chart

The data file's path, in quotes, comes first. The others are optional, in
any order, each `key=value`:

| Argument | What it is |
|---|---|
| `x` | the column of the categories along the x axis, for bars and lines |
| `category` | the column naming a pie's slices |
| `caption` | the text under the chart: a string, `"…"`, or `@format(…)` for text with markup |
| `xlabel` | the x axis' title, as a string |
| `ylabel` | the y axis' title, as a string |
| `width` | how wide the chart is set, as a string: a number and a unit |
| `height` | how tall the chart is set, as a string: a number and a unit |

A chart of bars and lines names its categories with `x`; a pie names its
slices with `category`. One of them is required, never both. The x axis
lists the categories as they are, in the file's order.

`width` and `height` are written as an [image's](../figures/#size-and-label).
By default a chart is as wide as the text, and 0.6 times as tall. A legend
that needs more than half the chart's height makes the chart taller, and a
chart too tall for a page is made smaller, text and all. In a callout, a
chart is drawn as on the page and made narrower as a whole, to keep its
share of the callout's width.

A [label](../references/) goes after the closing `)` of `@chart(…)`.

## Series

Each line between `@chart(…)` and `@end(chart)` holds one series, or is
blank:

| Series | What it draws |
|---|---|
| `@bar("column")` | the column's values as bars, side by side with the other series' |
| `@line("column")` | the column's values as points joined by a line |
| `@pie("column")` | the column's values as a pie's slices |

A bar or a line takes, after its column:

| Argument | What it is |
|---|---|
| `label` | the series' name in the legend, as a string; the column's name by default |
| `color` | its color, as a string: a color name, `#rrggbb` or `#rrggbbaa`, as for [color](../text/) |

Bars and lines may be drawn together, up to 16 series, and share one y axis
that includes 0. With two or more of them, a legend lists their names. A
series without `color` takes the next color of a sequence that reads well
in print and on screen; one with `color` doesn't use one up. A color's
transparency is not drawn yet: it is drawn opaque.

A pie is a chart's only series and takes nothing after its column. Its
slices go clockwise from twelve o'clock, in the file's order, each with its
own color, and its legend lists every category.

## The data file

The file is CSV, as most spreadsheets save it: values separated by commas,
a value in `"…"` when it holds a comma, a quote or a line break, and `""`
for a quote in it. Its first line names the columns; every other line is a
row, with as many values as the first. It is UTF-8 text.

A value is a number written with `.` for the decimal point and no thousands
separators: `12`, `-0.5`, `1e6`, `2.5E-3`. In bars and lines, an empty cell
is a missing value: its bar isn't drawn, and the line breaks there. In a
pie, every value is a number of 0 or more, and they add up to more than 0;
a slice of 0 has no wedge, but is listed in the legend.

A chart reads at most 4 MiB, 10,000 rows and 256 columns, and draws at most
20,000 bars and points; a pie lists at most 64 categories. Like an image,
the file is in the document's folder or a folder under it, written as its
path from the document: no `/` first, no `..` and no `:`.

## In the editor

With the caret outside it, a chart is drawn as the PDF draws it; inside
it, its text shows, to edit. Clicking it puts the caret in it. Typing a
chart's path suggests the CSV files near the document.

A chart is read from its file again when rinee's window comes back to the
front, so a file changed in a spreadsheet shows when you return.

## Errors

These are errors, which keep the document from being exported:

- a file that is missing, outside the document's folder, too large, or not
  CSV as above;
- a column the chart names that the file doesn't have, or has twice;
- an empty category;
- a value that isn't a number, or, in a pie, one that is negative or
  missing;
- a series with no values at all;
- `x` and `category` both, or neither; bars or lines with `category`, or a
  pie with `x`; more than one pie, or a pie with bars;
- a line in the chart that isn't a series, or `@end(…)` naming something
  else;
- a chart left open: one without `@end(chart)` runs to the end of the
  document.

What is wrong with a chart's file shows as the chart is drawn: the chart
then shows its text, underlined, with what is wrong in its tooltip.
