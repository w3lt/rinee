---
title: Files, saving and windows
description: Opening, saving, auto save, recovering unsaved work, and windows.
sidebar:
  order: 8
---

rinee opens and saves Rin documents, `.rin` files, and no other kind.

## Saving

- **⌘S** saves and **⇧⌘S** saves as. A document with no file yet is offered
  its `title`, or else its first heading, as the file name.
- **File › Auto Save** saves a document that already has a file after each
  pause in typing. It is off until you turn it on.
- **File › Revert to Saved** drops the unsaved changes, after asking.
- **File › Rename…** renames the document in its folder; it stays a `.rin`
  file. Unsaved changes stay unsaved, and Open Recent follows it.
- **File › Show in Finder** (**Show in Folder** on Windows) shows the file in
  its folder.

## Unsaved work is kept

Unsaved work is kept aside whenever you pause typing for two seconds. If
rinee closes without saving, after a crash or a forced quit, and some work
was kept aside, it offers to restore that at the next launch; what you typed
after the last pause is lost. Changes you chose to discard are not kept.

If another program changes the open file, rinee reloads it when there are no
unsaved changes. Otherwise, saving asks before replacing the other version.

## Opening

- **⌘O** opens a document, and **File › Open Recent** lists the last ten.
- **⇧⌘P** finds one by name: see [Quick Open](../find/#opening-a-document-by-name).
- Double-clicking a `.rin` file, or dropping it on a window, opens it too.

## Windows

**⇧⌘N** (**File › New Window**) opens another window. A file you open with
**File › Open** or **Open Recent**, from Finder or Explorer, or by dropping it
on a window goes into the current window only while it holds a blank untitled
document; otherwise it gets a window of its own. A file that is already open
brings its window forward.

A document picked in the Files panel, Quick Open or Find in Folder takes the
place of the current one in its window, after asking about unsaved changes.
To keep both open, right-click it in the Files panel and choose **Open in New
Window**.

Each window keeps its own unsaved work, and quitting asks about each. The
first window reopens at its last size and position.

## Limits

- Documents up to 20 MB open. A larger file, such as a log or a data dump, is
  refused with its size rather than slowing the editor down.
- Documents are UTF-8 text. rinee refuses a file in another encoding, reads
  Windows line endings (`\r\n`) as `\n`, and saves UTF-8 with `\n` line
  endings and no byte order mark.
