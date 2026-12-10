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

A line of three or more backticks opens a block, and a line of as many
backticks, with nothing after them, closes it. The language goes after the
opening backticks only.

````rin
```python
def mean(xs):
    return sum(xs) / len(xs)
```
````

Nothing inside code is read as Rin. To show a fence of three backticks in a
block, open the block with four.

## Highlighted languages

The editor highlights Rust, Python, JavaScript and TypeScript, C and the
languages like it, Go, Java, shell, SQL, R, MATLAB and Octave, Julia, JSON,
Mermaid, YAML and TOML. Typing a language after the backticks suggests these.
Code in other languages shows unhighlighted.
