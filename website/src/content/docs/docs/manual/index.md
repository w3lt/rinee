---
title: The Rin language
description: How Rin works, and where each part of it is described.
sidebar:
  label: Overview
  order: 0
---

Rin is the language rinee documents are written in. It is Markdown with what
documents meant to be read need: color, numbered math, theorems, captioned
figures and tables, cross-references, citations and callouts. A Rin file is
plain text, saved with the `.rin` extension.

Two rules shape all of it:

- **One way to write each thing.** Emphasis is `*text*`, never `_text_`; a
  caption is always `caption=…`, for a table as for a figure.
- **Nothing becomes markup by guesswork.** What isn't written as markup is
  text. `{hello}` is not a color, so it stays as written; a web address
  typed into a sentence stays plain text until you write it as a link.

When something is written wrong, rinee doesn't guess what you meant: it
underlines it in red and says what to write instead. See
[Errors and warnings](../errors/).

## A first look

```rin
---
title: Add-in benchmark
author: Research team
toc: true
---

# Summary {#sec-summary}

Our add-in was {green}**fastest**{/} on 4 of 5 tasks (@ref(tbl-speed)).

@table(caption="Task time in seconds", align=[left, right, right]) {#tbl-speed}
@header(Tool; Word; Excel)
@row(Ours; {bg:#d4f7d4}1.2s{/}; 0.9s)
@row(Other; 2.8s; 1.4s)
@end(table)

@callout(theorem) {#thm-conv}
@title(Convergence)
If $@abs(r) < 1$ then

@math() {#eq-geom}
@sum_@(n=0)^@infinity r^n = 1/@(1 - r)
@end(math)
@end(callout)

By @ref(thm-conv) and @ref(eq-geom), the series converges.
```

## Blocks and lines

A block (a heading, a list, a table, a formula) starts at the start of a
line. Blocks don't nest, except in a callout: a list item, a definition,
a footnote and a quote line are each one line of text. A line starting with
a space continues a paragraph, and is an error anywhere else. A blank line
ends a paragraph.

## In the app

**Help › Rin Guide** opens a short document showing the language, rendered,
to read or try things in. **File › New from Template** starts a technical
report, a proposal or math notes with the usual sections in place.

## The pages of this manual

- [Text formatting](text/): emphasis, highlight, color, links.
- [Structure](structure/): headings, lists, quotes, rules, page breaks.
- [Front matter](front-matter/): the title, author and settings.
- [Math](math/) and [the Rin math language](math-language/).
- [Tables](tables/), [figures](figures/), [charts](charts/) and [plots](plots/).
- [Labels and references](references/).
- [Callouts and environments](callouts/).
- [Definition lists and footnotes](definitions-and-footnotes/).
- [Citations and sources](citations/).
- [Code](code/).
- [Escaping](escaping/): writing a character as itself.
