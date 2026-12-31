---
title: Editing tables
description: Typing in cells, selecting them, and changing rows and columns.
sidebar:
  order: 4
---

A table is edited where it is drawn: click a cell and type. **Insert › Table**
starts one. How a table is written is in the [Rin manual](../../manual/tables/).

## Typing in a cell

A cell holds what a line of text does: formatting, formulas, links and
references. A character that would end the cell, such as `;`, is written with
a `\` in the source, which the cell doesn't show.

**Tab** goes to the next cell, and from the last one it adds a row; in a [CSV
file's table](#tables-from-a-csv-file) it leaves the table instead. A cell
holds no line break, so **⇧Enter** does nothing in one.

**Enter** selects the cell the caret is in, and **Enter** again goes back to
typing in it. The keys do one thing or the other:

| Key | Typing in a cell | With cells selected |
|---|---|---|
| Enter | selects the cell | goes to the end of its text |
| A character | is inserted | replaces the cell's text |
| Tab, ⇧Tab | the next, the previous cell | the same, selecting it |
| Arrows | move the caret, and on to the next cell | select another cell; with ⇧, more cells |
| Backspace | deletes a character | clears the cells |
| Esc | selects the cell | leaves the table |
| ⌘A | selects the cell's text, then all the cells | selects all the cells, then the document |

With several cells selected, Enter, Tab and typing are for the one you
started from.

## Selecting and copying

Drag from one cell to another to select those between them, or hold **⇧** and
click. **⌘L** selects the row.

Cells you copy paste in a spreadsheet or in Word as cells. In a table, they
paste in one cell, as its text with spaces between: rinee can't paste over
several cells.

Bold and the other formats work on text in a cell, not on selected cells.

## Rows and columns

With the pointer on a table, its controls show:

- The handle of a row or column selects it with a click, and more with a
  ⇧-click. Drag it to move the row or column.
- **+** under the table adds a row, and **+** at its right a column.
- **</>** at its top right is [Edit Source](#the-source).

**Format › Table**, or a right click in the table, inserts, deletes, moves
and aligns rows and columns. **⌥↑** and **⌥↓** move the row too, and with
cells selected **⌥←** and **⌥→** move the column. Header rows stay above the
others. When an action can't be done, the status bar says why.

## Merging cells

Select the cells, then choose **Format › Table › Merge Cells**. The merged
cell holds the text of all of them. **Split Cells** makes them separate again,
with the text in the first. Cells of the header don't merge with those below
it.

A row or column that is part of a merged cell moves together with the others
it covers.

## The source

**Edit Source** (**⌥⌘T**) shows a table as it is written. It is drawn again
when the caret leaves it, or with **⌥⌘T** again. Clicking the caption opens
the source too, to edit it there.

A few things take the source: a caption, a label, and `**` meant as two
asterisks in a cell.

A table with something wrong in its rows, such as a missing cell, can be typed
in, but its rows and columns change only once that is fixed.

## Tables from a CSV file

The cells of a [CSV file's table](../../manual/tables/#tables-from-a-csv-file)
can be selected and copied, not changed. Its columns can be aligned, moved and
deleted: that changes what the table draws, never the file. A deleted column
comes back with **⌘Z**, or by adding its name to `columns` in the source.

If any column the table draws has an empty name, one with a line break in it, or
the same name as another, none of its columns can be moved or deleted, only
aligned.
