---
title: Code
description: Inline code and code blocks, with the languages highlighted.
sidebar:
  order: 13
---

## Inline code

Text between backticks is code, set in a monospace font and taken as
written: `` `x * y` `` shows its asterisks. To put a backtick in the code,
surround it with more backticks: ``` ``a ` b`` ```.

## Code blocks

A block of code starts with `@code(lang)` on a line of its own, or
`@code()` for plain text, and ends with `@end(code)` on a line of its own.
The language is a name, as in any command's arguments: letters, digits,
`_`, `-`, `:` and `.`, starting with a letter or a digit. Digits alone are a
number, not a name, and so no language; neither is a quoted string.

```rin
@code(python)
def mean(xs):
    return sum(xs) / len(xs)
@end(code)
```

Nothing inside code is read as Rin. Only a line starting `@end(code)` ends
the block, so a code block can't hold one; a line holding `@end(code)`
after a space is code.

## Highlighted languages

The editor highlights Rust, Python, JavaScript and TypeScript, C and the
languages like it, Go, Java, shell, SQL, R, MATLAB and Octave, Julia, JSON,
Mermaid, YAML and TOML. Typing a language in `@code(` suggests these.
Code in other languages shows unhighlighted.
