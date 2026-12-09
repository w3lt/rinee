---
title: Find and replace
description: Finding in the document and in a folder, and opening documents by name.
sidebar:
  order: 3
---

## In the document

**⌘F** finds and **⌥⌘F** replaces. **⌘G** and **⇧⌘G** step to the next and
previous match.

Three buttons change how text matches:

- **Aa** matches case.
- **W** matches whole words.
- **.\*** takes a regular expression. In the replacement, `$1` or `${name}`
  writes what a group matched: finding `Fig\. (\d+)` and replacing with
  `@ref(fig-$1)` turns “Fig. 3” into a reference.

## In a folder

**⌥⇧⌘F** (**Edit › Find in Folder…**) finds text in every document under the
Files panel's folder, or this document's folder. Each line found is listed
with its document and line number; **Enter** opens it with the text
selected. With nothing selected, it shows the last search again.

## Opening a document by name

**⇧⌘P** (**File › Quick Open…**) finds a document under the Files panel's
folder, or this one's, by a few letters of its name or path. **↑** and
**↓** pick, and **Enter** opens it.
