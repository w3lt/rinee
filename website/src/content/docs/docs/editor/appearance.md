---
title: Appearance
description: Light and dark, zoom, and your own styles with custom CSS.
sidebar:
  order: 9
---

## Light and dark

**View › Appearance** picks a light or dark look for every window, or follows
the system's, which is the default.

## Zoom

**⌘=** and **⌘-** zoom the text in and out, and **⇧⌘0** returns to actual
size.

## Your own look

A `custom.css` file in rinee's data folder is laid over rinee's styles:

| System | Data folder |
|---|---|
| macOS | `~/Library/Application Support/com.w3lt.rinee` |
| Windows | `%APPDATA%\com.w3lt.rinee` |

**View › Appearance › Custom CSS…** opens the file, creating it if needed.
rinee reads it again whenever you come back to a window, so you can edit it
and switch back to see the change.

The easiest things to change are the variables at the top of rinee's own
styles: `--fg` (text), `--bg` (background), `--accent` (links and the
interface's highlights) and `--font-text` (the document's font). The dark
look sets its colors with selectors of its own, so a color for it is written
under them too:

```css
/* Both looks */
:root {
	--font-text: Georgia, serif;
	--bg: #fbfaf7;
}

/* The dark look, picked in View › Appearance or followed from the system */
:root[data-theme="dark"] {
	--bg: #15171a;
}
@media (prefers-color-scheme: dark) {
	:root:not([data-theme="light"]) {
		--bg: #15171a;
	}
}
```
