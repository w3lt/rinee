//! Pasted plain text's LaTeX math in rinee's form.

/// Pasted plain text with its LaTeX math in rinee's form: `\( … \)` and
/// `\[ … \]` (as AI chats write them) become `$ … $` and `$$` blocks, and
/// LaTeX inside `$`s becomes Rin. Code is left alone. None when nothing
/// changes.
pub fn latex_text(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut fence: Option<&str> = None;
    let mut rest = text;
    let mut changed = false;
    while !rest.is_empty() {
        let line_end = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let line = &rest[..line_end];
        let trimmed = line.trim_start();
        if let Some(f) = fence {
            if trimmed.starts_with(f) {
                fence = None;
            }
            out.push_str(line);
            rest = &rest[line_end..];
            continue;
        }
        if let Some(f) = ["```", "~~~"].into_iter().find(|f| trimmed.starts_with(f)) {
            fence = Some(f);
            out.push_str(line);
            rest = &rest[line_end..];
            continue;
        }
        // `\[` on a line of its own, maybe running over several lines.
        let indent = line.len() - trimmed.len();
        if trimmed.starts_with(r"\[")
            && let Some(close) = rest.find(r"\]")
        {
            let math = &rest[indent + 2..close];
            let after = rest[close + 2..].find('\n').map_or(rest.len(), |i| close + 2 + i);
            out.push_str(&rest[..indent]);
            out.push_str(&format!("$$\n{}\n$$", convert(math.trim(), true)));
            out.push_str(rest[close + 2..after].trim_end());
            rest = &rest[after..];
            changed = true;
            continue;
        }
        let (l, c) = inline_latex(line);
        changed |= c;
        out.push_str(&l);
        rest = &rest[line_end..];
    }
    changed.then_some(out)
}

/// One line with `\( … \)` and LaTeX `$ … $` converted, code spans kept.
fn inline_latex(line: &str) -> (String, bool) {
    let mut out = String::with_capacity(line.len());
    let mut changed = false;
    let mut i = 0;
    let b = line.as_bytes();
    while i < b.len() {
        match b[i] {
            b'`' => {
                let ticks = b[i..].iter().take_while(|&&c| c == b'`').count();
                let fence = &line[i..i + ticks];
                let end = line[i + ticks..].find(fence).map_or(line.len(), |e| i + ticks + e + ticks);
                out.push_str(&line[i..end]);
                i = end;
            }
            b'\\' if line[i..].starts_with(r"\(") => match line[i + 2..].find(r"\)") {
                Some(e) => {
                    out.push_str(&format!("${}$", convert(line[i + 2..i + 2 + e].trim(), false)));
                    i += 2 + e + 2;
                    changed = true;
                }
                None => {
                    out.push_str(r"\(");
                    i += 2;
                }
            },
            b'\\' => {
                // An escaped character, `\$` among them, stays as it is.
                let n = line[i + 1..].chars().next().map_or(0, char::len_utf8);
                out.push_str(&line[i..i + 1 + n]);
                i += 1 + n;
            }
            b'$' => {
                let ticks = if line[i..].starts_with("$$") { 2 } else { 1 };
                let close = line[i + ticks..].find(&line[i..i + ticks]).map(|e| i + ticks + e);
                match close {
                    Some(e) if crate::latex::looks_like_latex(&line[i + ticks..e]) => {
                        let math = convert(line[i + ticks..e].trim(), ticks == 2);
                        let d = &line[i..i + ticks];
                        out.push_str(&if ticks == 2 { format!("{d} {math} {d}") } else { format!("{d}{math}{d}") });
                        i = e + ticks;
                        changed = true;
                    }
                    Some(e) => {
                        out.push_str(&line[i..e + ticks]);
                        i = e + ticks;
                    }
                    None => {
                        out.push_str(&line[i..]);
                        i = line.len();
                    }
                }
            }
            _ => {
                let n = line[i..].chars().next().map_or(1, char::len_utf8);
                out.push_str(&line[i..i + n]);
                i += n;
            }
        }
    }
    (out, changed)
}

/// Rin math for LaTeX, or the LaTeX as it is when it can't be converted.
fn convert(latex: &str, display: bool) -> String {
    if crate::latex::looks_like_latex(latex) {
        crate::latex::to_rin(latex, display).unwrap_or_else(|_| latex.to_owned())
    } else {
        latex.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latex_in_plain_text_becomes_rin() {
        let chat =
            "The area is \\(\\pi r^2\\), so\n\n\\[\n\\int_0^1 x\\,dx = \\frac{1}{2}\n\\]\n\nand $\\alpha$ too.\n";
        assert_eq!(
            latex_text(chat).as_deref(),
            Some("The area is $@pi r^2$, so\n\n$$\n@int_0^1 x dx = 1/2\n$$\n\nand $@alpha$ too.\n")
        );
        // One-line display math, and `$$` inline.
        assert_eq!(latex_text("\\[ x^{2} \\]").as_deref(), Some("$$\nx^2\n$$"));
        assert_eq!(latex_text("so $$\\beta_{1}$$ ok").as_deref(), Some("so $$ @beta_1 $$ ok"));
        // Prices, Rin math, escapes and code stay.
        assert_eq!(latex_text("It costs $5 and $10, or $x^2$. \\$ \\{"), None);
        assert_eq!(latex_text("Use `$\\alpha$` here\n```\n\\(x\\)\n```\n"), None);
        // LaTeX it can't convert still gets rinee's delimiters.
        assert_eq!(latex_text("\\(\\foo{x}\\)").as_deref(), Some("$\\foo{x}$"));
    }
}
