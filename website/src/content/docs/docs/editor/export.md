---
title: Export and print
description: Making a PDF, printing, and what can stop an export.
sidebar:
  order: 7
---

## Export

**⇧⌘E** (**File › Export PDF…**) exports the document to PDF. **⌥⌘E**
(**Export PDF Again**) exports again to the same file without asking.

**⌘P** prints the document as its PDF, so the printed pages match the export.

## Fonts

The PDF is set in STIX Two Text, its code in Noto Sans Mono and its formulas
in STIX Two Math, with Noto Serif CJK for Chinese, Japanese and Korean
(Japanese forms). rinee embeds them in the PDF. They cover Latin (Vietnamese
included), Greek, Cyrillic and CJK. A character none of them has shows as a
box, and the export warns about it.

The front matter's [`font`](../../manual/front-matter/#fonts) sets the text in
another font. Formulas stay in STIX Two Math, their quoted text in the
text's font.

## What the PDF follows

The front matter's `title`, `subtitle`, `author`, `date`, `abstract`, `toc`,
`numbering`, `paper`, `lang`, `font` and `fontsize` all shape the PDF. See
[Front matter](../../manual/front-matter/).

## When a document won't export

A document with errors isn't exported or printed: rinee selects the first
error and says what is wrong, with how many more there are. A missing image
or font is found only as the PDF is made, and listed in a message. Warnings
don't stop it: the PDF is made, and rinee says what they are. See
[Errors and warnings](../../errors/).

A few problems are found only when the PDF is made:

- an image it can't read,
- a `font` it can't use,
- characters no font has,
- formulas it can't typeset yet.
