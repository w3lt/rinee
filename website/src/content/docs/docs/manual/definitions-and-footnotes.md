---
title: Definition lists and footnotes
description: Terms with their definitions, and notes at the foot of the page.
sidebar:
  order: 10
---

## Definition lists

A term on its own line, then `: ` and its definition on the line right under
it. A term can have several definitions, each on its own line. A
definition's further lines are indented 4 spaces.

```rin
Latency
: The time from a request to its answer.

Throughput
: The work done in a unit of time.
: Measured here in tasks per minute,
    over five runs.
```

## Footnotes

`[^id]` in the text marks a footnote, and `[^id]: ` with its text, anywhere in
the document, writes it. Its further lines are indented 4 spaces. Footnotes
are numbered in the order they are referred to; the id is only a name.

```rin
The add-in was faster on every task[^runs].

[^runs]: Each task was run five times,
    and the median kept.
```

In the editor, away from the caret, the reference reads as its number, as in
the PDF, and shows the note on hover. A reference with no note is underlined
in red, since the PDF would drop it. **Insert › Footnote** adds one.
