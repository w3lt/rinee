---
title: Your first document
description: Write a short report in Rin, from an empty document to a PDF.
sidebar:
  order: 2
---

This tutorial writes a one-page report comparing two tools, and exports it
to PDF. It takes about ten minutes. Open rinee: it starts with an empty,
untitled document.

## 1. Give it a title

Type the front matter: the document's title and author, between two lines of
`---`, first in the file.

```rin
---
title: Note-taking tools
author: Your name
---
```

**Insert › Document Info** writes these lines for you, with today's date.

## 2. Add headings and text

A `#`, a space and a title make a heading. Below the front matter, write:

```rin nocheck
# Summary

We compared two tools for a month. *Inkpad* was **faster** to search,
and ==both== kept our notes safe.

# Method
```

Notice that the `**` and `*` disappear when the caret leaves the line: rinee
shows the result, and brings the syntax back where you are typing. Click
into **faster** to see its stars again.

## 3. Make a list

Under **Method**, start a list with `- `. Pressing Enter continues it; Enter
on an empty item ends it.

```rin nocheck
- We used each tool for two weeks.
- We timed ten searches in each.
```

## 4. Add a table

A table starts with `@table(…)`, holds a `@header(…)` and a `@row(…)` a line,
their cells separated by `;`, and ends with `@end(table)`. `align` aligns
each column, `caption` captions the table, and `{#tbl-search}` labels it so
the text can refer to it.

```rin nocheck
@table(caption="Median search time", align=[left, right]) {#tbl-search}
@header(Tool; Search time)
@row(Inkpad; 0.4s)
@row(Notebook; 1.1s)
@end(table)
```

**Insert › Table** adds one to fill in.

## 5. Refer to the table

Back in the summary, refer to the table by its label:

```rin nocheck
Search times are in @ref(tbl-search).
```

rinee shows the reference as “Table 1”, as it will read in the PDF. Typing
`@ref(` lists the labels in the document.

## 6. Write a formula

Math goes between `$` signs in a line, or between `@math()` and
`@end(math)` lines for a formula of its own. Add a result section:

```rin nocheck
# Result

Inkpad searched $1.1/0.4 @approx 2.75$ times faster.
```

## The whole document

```rin
---
title: Note-taking tools
author: Your name
---

# Summary

We compared two tools for a month. *Inkpad* was **faster** to search,
and ==both== kept our notes safe. Search times are in @ref(tbl-search).

# Method

- We used each tool for two weeks.
- We timed ten searches in each.

@table(caption="Median search time", align=[left, right]) {#tbl-search}
@header(Tool; Search time)
@row(Inkpad; 0.4s)
@row(Notebook; 1.1s)
@end(table)

# Result

Inkpad searched $1.1/0.4 @approx 2.75$ times faster.
```

## 7. Save and export

Press **⌘S** (Ctrl+S on Windows) to save. rinee offers the title as the file
name, and saves a `.rin` file: plain text you can open anywhere.

Press **⇧⌘E** (Ctrl+Shift+E) to export a PDF. If the document had an error,
rinee would list it with its line instead; there is none here, so the PDF is
written. **⌘⌥E** exports again to the same file without asking.

## Where next

- **File › New from Template** starts a technical report, a proposal or math
  notes with the usual sections in place.
- **Help › Rin Guide** opens a short tour of the language, rendered, to try
  things in.
- The [Rin manual](../../manual/) covers every part of the language, and the
  [editor guide](../../editor/writing/) every part of the app.
