---
title: Front matter
description: The document's title, author and settings, at the top of the file.
sidebar:
  order: 3
---

Front matter is the document's title and settings: `key: value` lines between
two `---` lines, first in the file.

```rin
---
title: Add-in benchmark
subtitle: Spring measurements
author: Research team
date: 4 May 2026
abstract: We timed our add-in against the most used alternative.
toc: true
numbering: true
paper: a4
lang: en
fontsize: 11pt
---

# Method

We ran each task five times.
```

Each key may appear once. Values are taken as written, without quotes.
**Insert › Document Info** starts a file with a title, author and today's
date.

## Keys

| Key | Value |
|---|---|
| `title` | The document's title, set at the top of the PDF. |
| `subtitle` | A line under the title. |
| `author` | Who wrote it. |
| `date` | Any date, as you write it. |
| `abstract` | A summary set under the title, headed “Abstract” in the document's language. |
| `toc` | `true` for a table of contents, or `false`. |
| `numbering` | `true` to number headings, or `false` (the default). Numbers count from the largest heading used, so a document of `##` headings starts at 1. |
| `paper` | `a4` or `letter`. |
| `lang` | A language tag, such as `de` or `pt-BR`. References then read in that language (“Tabelle 1”), in the editor and the PDF alike, and quotation marks are set its way. |
| `font` | A font family's name, for the PDF's text: see below. |
| `fontsize` | `6pt` to `24pt`, such as `11pt` or `10.5pt`. |
| `citation-style` | How [citations](../citations/) and the list of sources are written: `ieee`, the default. |

Any other key, or a value not written this way, is an error. A language
rinee has no words for is a warning, and references then read in English.

## Fonts

Without `font`, the PDF is set in STIX Two Text. `font` names another family,
looked for in a `fonts` folder beside the document, then among the fonts
installed on the computer. The editor also sets formulas' text in it, or in
STIX Two Text if it can't use it.

The export fails, and says why, if the font isn't found, if its license
forbids embedding it, or if it lacks a face the document uses, such as bold
for headings.
