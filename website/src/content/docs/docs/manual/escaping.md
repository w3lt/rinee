---
title: Escaping
description: Writing a character as itself when it would otherwise be markup.
sidebar:
  order: 15
---

A `\` before any ASCII punctuation character writes that character as
itself, without its meaning in Rin:

| Write | For |
|---|---|
| `\*` | an asterisk, not emphasis |
| `\$` | a dollar sign, not math |
| `\@` | an at sign, not a reference |
| `\#` | a `#` at the start of a line, not a heading |
| `\"` | a straight quotation mark, not a curly one |
| `\(`, `\)` | a parenthesis without its pair, in a title or `@format(…)` |
| `\\` | a backslash |

```rin
It costs \$5, \*not\* \$50. Ask \@support.
\# is not a heading here.
```

A `\` at the end of a line is a [line break](../text/#line-breaks).

## Parentheses

A `)` ends a callout's `@title(…)` and a `@format(…)`, so parentheses in
their text come in pairs. Write `\(` or `\)` for one without its pair:

```rin
@callout(note)
@title(Response time (ms) on \(0, 1])
Lower is better.
@end(callout)
```

Parentheses in code, in a formula and in a command need no pair of their
own there: `` @title(The `(` key) ``. Elsewhere in text, parentheses are
only text.

## What is already literal

- Text that isn't markup is text. Braces that aren't a color, `{hello}`,
  stay as written; so do underscores and a bare web address.
- Nothing inside code is read as Rin.
- Inside math, Rin math's own rules apply: see its
  [escapes](../math-language/#escapes).
