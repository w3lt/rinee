---
title: Math
description: Inline formulas, display formulas, several lines and numbering.
sidebar:
  order: 4
---

Formulas are written in [Rin math](../math-language/), which reads the way it
looks: `x^2`, `a/b`, `@alpha`, `@sqrt(x)`.

## Inline

Between `$` and `$`, in a line of text:

```rin
The area of a circle is $@pi r^2$, and $e^@(i@pi) = -1$.
It costs \$5.
```

`\$` writes a dollar sign.

## Display

`@math()` on a line of its own, the formula on one line or several, then
`@end(math)` on a line of its own:

```rin
@math()
x = @(-b @pm @sqrt(b^2 - 4ac))/2a
@end(math)
```

A line that starts with a relation, such as `=` or `<=`, continues the line
before and lines up under its first relation, as written by hand. Any other
line is an equation of its own.

```rin
@math()
(a+b)^2 = (a+b)(a+b)
        = a^2 + 2ab + b^2
@end(math)
```

## Numbering

A label after `@math()` numbers the formula, and lets the text
[refer](../references/) to it:

```rin
@math() {#eq-geom}
@sum_@(n=0)^@infinity r^n = 1/@(1 - r)
@end(math)

@ref(eq-geom) holds when $@abs(r) < 1$.
```

## In the editor

The editor shows a formula typeset as the PDF sets it, and its source while
the caret is in it. A formula that doesn't parse stays as its source,
underlined in red, and its tooltip says why. **⌘M** makes the selection a
formula, and **Insert › Math Block** adds a display formula.

Nothing inside a formula is read as other Rin: `*` is a multiplication dot
there, not emphasis.
