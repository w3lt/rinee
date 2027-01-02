# Rin tables

A table is a command block: its arguments configure it, and its body holds
its rows, a command each.

```rin
@table(caption="Memory, by language", align=[left, right, right]) {#tbl-memory}
@header(Language; Memory; <)
@header(^; Idle; Busy)
@row(Rust; 4 MB; 9 MB)
@row(Go; 7 MB; 15 MB)
@end(table)
```

Or it draws a CSV file, and is one command:

```rin
@table("data/memory.csv", columns=["language", "idle"], align=[left, right])
```

This document defines what a table is and how it is drawn: by rinc, which
reads it, and by the editor and the PDF, which draw it. The words *error* and
*warning* are those of `Analysis::diagnostics`; a document with an error isn't
exported.

## Grammar

```ebnf
table      = rows-table | file-table ;
rows-table = "@table(" [ option { "," option } ] ")" [ label ] EOL
             { blank } header-row { blank | header-row } { blank | body-row }
             "@end(table)" ;
file-table = "@table(" string { "," ( option | columns ) } ")" [ label ] EOL ;
columns    = "columns" "=" "[" string { "," string } "]" ;
option     = "caption" "=" ( string | "@format(" text ")" )
           | "align"   "=" "[" align { "," align } "]" ;
align      = "left" | "center" | "right" ;
label      = " {#" name "}" ;

header-row = "@header(" cells ")" EOL ;
body-row   = "@row(" cells ")" EOL ;
cells      = cell { ";" cell } ;
cell       = ws ( "<" | "^" | text | empty ) ws ;
```

This is the grammar of tables with nothing wrong. Every row must also have as
many cells, and merged cells must form rectangles, as below. What is read of
any other table is [recovery](#recovery), always with an error.

- `@table`, `@header`, `@row` and `@end(table)` each start a line.
- A first argument without a key is the file's path. Such a table has no body
  and no `@end(table)`.
- Options come in any order, each once, and may take several lines.
- Nothing follows a row's `)` on its line.
- A table may stand wherever a command block may: in the document or in a
  callout.

## Rows and cells

- `;` separates a row's cells. `\;` is a semicolon in one.
- A `;` is text inside parentheses, code, math, a command's arguments and a
  link's address. Inside a style, a color or a link's text it separates cells,
  so it must be escaped there.
- A `)` that closes no `(` of the text ends the row. `\(` and `\)` are text
  and aren't counted.
- Cells hold inlines, as a paragraph does. The spaces around a cell's text are
  no part of it. A cell may be empty: `a; b;` is three cells, and `@row()` one.
- A row may take several lines. A line break in it is a space, and so are
  blank lines. A `\` ending a line is text. An inline ends on the line it
  starts, as in a paragraph.

| Source | Cells |
|---|---|
| `@row(France; 1,200.50; Paris)` | 3 |
| `@row(Note; First\; second; Done)` | 3 |
| ``@row(Rust; `let x = 42;`; Example)`` | 3 |
| `@row(Link; [Example](https://example.com/a;b); URL)` | 3 |
| `@row(Rust;; 4 MB)` | 3, the second empty |
| `@row(f(a; b); c)` | 2 |
| `@row(**a; b**)` | 2, with a literal `**` in each |

## Header and columns

- A table starts with one `@header(…)` or more: the header. None comes after a
  `@row(…)`. A table of only a header is one.
- The first row sets how many columns the table has; every other has as many
  cells.
- `align` has a word for each column, which applies to the header too.
  Without it every column is `left`. Alignment is never taken from what the
  cells hold.

## Merged cells

- A cell of only `<` joins the cell on its left; one of only `^`, the cell
  above. `\<` and `\^` are text.
- Cells joined are one cell, which covers a rectangle, in the header or in the
  rows. Three things are errors, the cell then being text: a cell with none to
  join; cells joined that don't form a rectangle; and a header's cell joined
  by a row's.
- A merged cell aligns as its first column does. Its text is at its top.

rinc finds which cells are merged (`CellPlace`), once for all that draws them.

## Tables from files

- The path is relative to the document's folder, stays in it, and ends in
  `.csv`, in any case. The file is read as a chart's is, once for all that
  draws it.
- The file's first record is the header, one row. Its cells are text as it is:
  no markup, no merged cells, straight quotes. A line break in one is kept,
  one at its end too; spaces around its text and repeated ones aren't drawn.
- `columns` names the columns drawn, in order, exactly as the file's header
  does. Each names one column of the file. Without it, all are drawn.
- `align` has a word for each of `columns`, or, without it, each of the
  file's.
- A table draws at most 20,000 cells of a file, its header's included. A
  document's tables draw at most 100,000 of them in all, holding at most 1 MiB
  of text, spent in the document's order: one that doesn't fit takes nothing,
  and a later one may fit. Nothing is cut short to fit: a table past a limit
  is an error.
- A file with only a header is drawn, with a warning.

## Caption, label and number

- `caption="…"` is taken as written; `caption=@format(…)` is Rin text, which
  may hold references, citations and footnotes.
- A table with a caption or a label has a number, counted among tables.
- The caption is above the table. It is read before the cells, so its
  footnotes are numbered before theirs.

## Recovery

A table with errors is still read and drawn, so that it can be written a
letter at a time.

- A line starting `@row(` or `@header(` ends a row left open before it, as
  `@end(table)` does. So nothing in a row changes how the next is read.
- What is left open inside a row on a line, such as code or a formula, takes
  the rest of the line, and the row's `)` if it is there. Only that is
  reported: neither the row nor how many cells it has.
- The header is the first rows, up to the first `@row(…)`. A `@header(…)` after
  it is drawn as a row, with an error. Without a header all rows are the
  body's.
- A first row left open doesn't set how many columns there are if another row
  isn't.
- Cells a row lacks are empty. Those past the last column aren't drawn, and
  neither is a line of the body that is no row. The tree says where they are
  (`Grid::omitted`), and the editor says under the table how many there are.
  What isn't drawn isn't part of the document: a footnote it refers to has no
  number for it.
- A table has at most 4 times as many cells as its rows have bytes.
- What a file's table can't draw, for its file or its arguments, shows its
  source in the editor. So does a table without a row: one left open in its
  arguments holds the text after it.
- A word of `align` that isn't one is `left`. Columns past its end are `left`.

## Drawing

The editor and the PDF agree on the table's text, order, merged cells and
alignment. Line breaks and widths differ, as their fonts do.

- A rule above the table, one under its header, one under it; and a thin one
  under each heading over several columns of others.
- The header is bold.
- Text is at the top of its cell. A row whose cells are all joined to others
  is a line high.

### Columns in the PDF

A column has a *natural* width, its widest line; a *minimum*, its widest word;
and a *floor*, its minimum or 6 em, whichever is less, but no less than a
formula or a letter in it.

1. If the natural widths fit the page's column, or the callout's, the columns
   have them and share the rest.
2. If not, each is between its minimum and its natural width.
3. If the minimums don't fit, each is between its floor and its minimum, and
   words wider than their column break, between what a reader sees as
   letters.
4. If the floors don't fit, it is an error.

What a merged cell needs beyond what its columns have is shared among them.

### Pages in the PDF

Whatever the rest says: nothing is lost, nothing but the header is drawn
twice, nothing is outside the margins, and the order is kept.

These hold as far as they can together; when they can't, the last gives way
first.

1. The header is followed, on its page, by the first line of a row.
2. The headings right over the table, the caption, its footnotes, the header
   and the first line of the first row are on one page.
3. The header is repeated on each page the rows go on to, if it takes at most
   half of a page.
4. A row is on one page with its footnotes, and so are the rows a merged cell
   ties together. If no page holds those, each row still is, by the cells it
   alone has.

Exactly:

- A row fits a page if it fits under the header repeated there. One that fits
  only without it is broken, and the header stays.
- A row that doesn't fit the room left is moved to the next page if it fits
  that, if need be with only the start of its last footnote; if not, it starts
  where it is. It starts on a page only if the first line of each of its cells
  fits.
- In a row broken by a page's end, each cell goes on from its next line at the
  top of the next page. A row ends once every cell ending in it is done.
- A repeated header is left out of a page only when a line due there wouldn't
  fit under it. It is back on the next.
- A header over half a page is drawn once. One taller than a page breaks as
  rows do.
- A caption that no page holds together with the header and a line of a row is
  set as a paragraph is, and the table follows it.
- A footnote is at the foot of the page of the first line that refers to it, a
  caption's or a cell's. It takes its room from the rows. A header repeated
  doesn't repeat its footnotes.
- A footnote is on one page if that can hold it with the row, or the rows a
  merged cell ties to it, the header over that, and for the first row the
  caption; or with the line, if no page holds the row. If not, it starts there
  and goes on at the foot of the next page, and no row goes under it but those
  tied to its own. One of a heading over the table, the caption or the header
  has the first row under it too. Of several that no page holds together, the
  first that fit one are whole.

### Layouts that can't be made

Each is an error, found when exporting, and no file is written:

| Cause | At |
|---|---|
| the columns' floors are wider than the page | the table's opener |
| a line of a cell, such as a formula, is taller than a page | the cell |
| a line of a footnote is taller than a page, or its first lines and the one referring to it are | the first reference |

## Errors

| Case | At | Message |
|---|---|---|
| a table left open | `@table` | `@table(…)` isn't closed |
| no header | `@table` | a table starts with a `@header(…)` |
| a header after a row | `@header` | a table's headers come before its rows |
| something else in the body | the line | a table holds its rows, each a `@header(…)` or `@row(…)` |
| a row elsewhere | the command | `@row(…)` goes in a table |
| a row left open | `@row(` | `@row(` isn't closed |
| too many cells | those past the last column | this row has 5 cells; the table has 4 |
| too few cells | the row's `)` | this row has 3 cells; the table has 4 |
| `<` or `^` with none to join | the cell | no cell on its left to join; no cell above to join |
| not a rectangle | the cell | these merged cells don't form a rectangle |
| merged over the header's end | the cell | a header cell can't join a row's |
| `align` of another length | the list | `align` has 2 entries; the table has 3 columns |
| another word in `align` | the word | an alignment is `left`, `center` or `right` |
| `@end(table)` after a file's table | the line | a table with a file has no `@end(table)` |
| a path that isn't a string | the argument | a table's file is a string |
| a path that can't be read | the path | as a chart's |
| `columns` without a file | the argument | `columns` picks from a file, and this table has none |
| `columns` with nothing, or an empty name | the list; the name | `columns` names a column or more; a column's name isn't empty |
| a column named twice | the second name | the column `a` is drawn already |
| a column the file hasn't, or has twice | the name | `s.csv` has no column `a`; `s.csv` has two columns `a` |
| too many cells in a file | the path | `s.csv` makes a table of 20,100 cells, and a table draws at most 20,000 |
| too many in the document's tables | the path | `s.csv` doesn't fit in the 100,000 cells a document's tables may draw from files; or in the 1 MiB of text |
| a file with only a header (warning) | the path | `s.csv` has no rows after its header |
| a character no font has, in a file (warning) | the path | as anywhere |
| an option a table doesn't have, or has already | the argument | a table has no `width`; `caption` is set twice |
