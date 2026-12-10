---
title: Structure
description: Headings, lists, tasks, quotes, rules and page breaks.
sidebar:
  order: 2
---

## Headings

`#` to `######`, a space, then the title: `#` is the largest heading and
`######` the smallest.

```rin
# Results

## Speed

### Word
```

Headings are unnumbered unless the front matter sets
[`numbering: true`](../front-matter/). A heading can take a
[label](../references/), `{#label}`, at its end, to be referred to.

## Lists

`- ` starts a bulleted item and `1. ` a numbered one. An item is one line of
text; lists don't nest.

```rin
- Measure the add-in on both machines
- Write the report

1. Install
2. Open a document
3. Export it
```

### Tasks

`- [ ] ` is a task to do and `- [x] ` one done. In the editor, clicking the
box toggles it.

```rin
- [x] Collect the timings
- [ ] Draft the summary
```

## Quotes

`> ` starts every line of a quote. Its lines are one paragraph of text: a
quote holds no other blocks.

```rin
> Simple things should be simple,
> complex things should be possible.
```

## Rules and page breaks

`---` on a line of its own draws a horizontal rule. `\newpage` on a line of
its own starts a new page in the PDF; the editor shows it as a dashed line.

```rin
The end of the first part.

---

\newpage

# Appendix
```

Only the first `---` lines of a file, before anything else, are
[front matter](../front-matter/).
