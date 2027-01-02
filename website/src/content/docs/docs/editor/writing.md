---
title: Writing
description: Live rendering, typing aids, selecting and moving text.
sidebar:
  order: 1
---

Shortcuts are written as on a Mac. On Windows, ⌘ is Ctrl, ⌥ is Alt and ⇧ is
Shift. The [shortcuts page](../../shortcuts/) lists both.

## Syntax only where you type

rinee has one surface: you write in the rendered document. Formatting shows
as you type, and its markers hide when the caret moves away. Click or arrow
into formatted text to edit its syntax: the `**` around a bold word comes
back while the caret is in it.

A formula shows typeset, and its source while the caret is in it. An image or
a formula you click on shows the source to edit. A [table](../tables/) stays
drawn, and you type in its cells.

## Typing

- **Enter** continues lists, quotes and definitions. On an empty list item, it
  ends the list.
- **⇧Enter** inserts a line break: a `\` ends the line. A list item or a table's
  cell can't hold one.
- Typing `(`, `[` or `{` adds its closer, which you can type over. With text
  selected on one line, it wraps the selection, and so do `*`, `` ` ``, `~`,
  `=` and `$` (twice for bold, strikethrough or highlight). Over a selection
  of several lines, it replaces the selection, as other characters do. Backspace in an empty pair
  removes both. **Enter** at the end of a line opening a code block, a formula
  (`@math()`) or a callout (`@callout(kind)`) that isn't closed adds its
  closing line, with the caret on a line between. **Edit › Pair Brackets** turns this off.
- Pasting inserts the clipboard's text as it is, without its formatting.
  Pasting a web address over selected text links the text.
- Spelling is checked as you type, but not in code, math or front matter.
  **View › Check Spelling** turns it off.

## Suggestions

As you type, rinee suggests what can come next. **↑** and **↓** pick one, and
**Enter** or **Tab** takes it.

| Type | To get |
|---|---|
| `@ref(` | the document's labels |
| `@cite(`, or `;` in one | the declared sources |
| `](#` | the document's headings |
| `[text](` | the documents in this one's folder and below |
| `@img("` | the pictures in this one's folder and below |
| `,` in an `@img(…)` | the image's `caption`, `width` and `height` not yet given |
| `,` in a `@table(…)` | the table's `caption` and `align` not yet given |
| `@code(` and a few letters | the languages rinee highlights |
| `:` and a few letters, as in `:tada` | emoji, by their GitHub shortcode; Enter puts the emoji itself in the text |

## Selecting

- **⌘L** selects the caret's line; pressed again, the next line too.
- **⌘D** selects the word at the caret.
- **⌘A** selects everything.

## Moving text

- **⌥↑** and **⌥↓** move the current line, or the selected lines, up or
  down: reorder list items and tasks. In a table, they move its row.
- **⌥⌘↑** and **⌥⌘↓** move the whole section around the caret, its
  subsections included, past the one beside it.
- Drag selected text to move it, or hold **⌥** while dragging to copy it. A
  dragged word brings one of its spaces along. Text dragged in from another
  app lands where you drop it.
- A bold word, link or formula whose text you select and drag, cut or delete
  takes its hidden markers with it.

On a Mac, **Ctrl+K** deletes to the end of the line and **Ctrl+Y** puts it
back, as in other Mac apps.

## Links and tasks

- **⌘-click** opens a link in your browser, or goes to the heading a `#`
  link names.
- Clicking a task's box checks or unchecks it, leaving the caret where it
  was. To edit the `[ ]` by hand, move the caret into it, from the start of
  the line or with ← from the task's text.
- **⌘Enter** does the same from the keyboard: it follows the link the caret
  is in, or else checks or unchecks the task.
