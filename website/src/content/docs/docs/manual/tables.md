---
title: Tables
description: Rows, alignment, merged cells and captions.
sidebar:
  order: 6
---

A table is rows of cells between `|`s, with a row of `---` under the header:

```rin
| Tool  | Word | Excel |
|-------|-----:|------:|
| Ours  | 1.2s | 0.9s  |
| Other | 2.8s | 1.4s  |
```

Every row has as many cells as the header.

A `|` in code, a formula, a command or a link's address belongs to it and
ends no cell. Anywhere else in a cell, write `\|` for one.

## Alignment

The row under the header aligns each column:

| Write | Aligns |
|---|---|
| `---` | left |
| `:-:` | center |
| `--:` | right |

Each may be longer, as in `|-----:|`, to line the source up.

## Merged cells

A cell holding only `<` joins the cell on its left; one holding only `^`
joins the cell above. The editor shows them merged; the PDF doesn't merge
cells yet, and draws a joined cell empty.

```rin
| Quarter | Sales | <     |
|---------|-------|-------|
| Q1      | 120   | 140   |
| ^       | 130   | 150   |
```

## Captions and labels

`: ` and the caption, on the line right after the table, captions it and
numbers it. A [label](../references/) at the caption's end lets the text
refer to it.

```rin
| Tool  | Time |
|-------|-----:|
| Ours  | 1.2s |
| Other | 2.8s |
: Task time in seconds {#tbl-speed}

@ref(tbl-speed) shows the times.
```

Cells hold text formatting, math and links, but not line breaks. For
editing tables in rinee, see [Tables in the editor](../../editor/tables/).
