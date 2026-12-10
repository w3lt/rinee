//! Tokens of Rin math. Whitespace only separates them; a line break is a
//! token only outside brackets, where it ends a line of display math.

use super::Span;
use super::library::{self, Entry};
use crate::Diagnostic;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Tok {
    Number(String),
    Letter(char),
    /// `@name`, without the `@`.
    Name(String),
    /// `@(`
    GroupOpen,
    Open(char),
    Close(char),
    Text(String),
    Escape(char),
    /// An ASCII operator or punctuation.
    Op(&'static Entry),
    Slash,
    Caret,
    Underscore,
    Prime,
    Bang,
    Comma,
    Semi,
    Newline,
}

/// The tokens of `src`. Text that isn't closed on its line is an error,
/// left out of the tokens and noted in `unclosed`: from its `"` to the end
/// of its line.
pub(crate) fn lex(src: &str, diags: &mut Vec<Diagnostic>, unclosed: &mut Vec<Span>) -> Vec<(Tok, Span)> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        let tok = match c {
            b' ' | b'\t' | b'\r' => {
                i += 1;
                continue;
            }
            b'\n' => {
                i += 1;
                if depth > 0 {
                    continue;
                }
                Tok::Newline
            }
            b'0'..=b'9' => {
                i = digits(b, i);
                if b.get(i) == Some(&b'.') && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
                    i = digits(b, i + 1);
                }
                Tok::Number(src[start..i].to_owned())
            }
            b'a'..=b'z' | b'A'..=b'Z' => {
                i += 1;
                Tok::Letter(c as char)
            }
            b'@' => {
                let end = i + 1 + b[i + 1..].iter().take_while(|c| c.is_ascii_alphabetic()).count();
                if end > i + 1 {
                    i = end;
                    Tok::Name(src[start + 1..end].to_owned())
                } else if b.get(i + 1) == Some(&b'(') {
                    i += 2;
                    depth += 1;
                    Tok::GroupOpen
                } else {
                    i += 1;
                    diags.push(
                        Diagnostic::error(start..i, "`@` starts a name or a group").help("write `@alpha` or `@(…)`"),
                    );
                    continue;
                }
            }
            b'(' | b'[' | b'{' => {
                i += 1;
                depth += 1;
                Tok::Open(c as char)
            }
            b')' | b']' | b'}' => {
                i += 1;
                depth = depth.saturating_sub(1);
                Tok::Close(c as char)
            }
            b'"' => match text(src, i) {
                Some((t, end)) => {
                    i = end;
                    Tok::Text(t)
                }
                None => {
                    let end = src[i..].find('\n').map_or(b.len(), |e| i + e);
                    diags.push(Diagnostic::error(i..end, "unclosed text"));
                    unclosed.push(i..end);
                    i = end;
                    continue;
                }
            },
            b'\\' => match b.get(i + 1) {
                Some(&p) if p.is_ascii_punctuation() => {
                    i += 2;
                    Tok::Escape(p as char)
                }
                _ => {
                    i = bad_escape(src, i, diags);
                    continue;
                }
            },
            b'/' => {
                i += 1;
                Tok::Slash
            }
            b'^' => {
                i += 1;
                Tok::Caret
            }
            b'_' => {
                i += 1;
                Tok::Underscore
            }
            b'\'' => {
                i += 1;
                Tok::Prime
            }
            b',' => {
                i += 1;
                Tok::Comma
            }
            b';' => {
                i += 1;
                Tok::Semi
            }
            _ if c.is_ascii() => match library::ascii_at(&src[i..]) {
                Some(e) => {
                    i += e.name.len();
                    Tok::Op(e)
                }
                None if c == b'!' => {
                    i += 1;
                    Tok::Bang
                }
                None => {
                    i += 1;
                    let ch = c as char;
                    diags.push(
                        Diagnostic::error(start..i, format!("`{ch}` has no meaning in math"))
                            .help(format!("write `\\{ch}` for the character")),
                    );
                    continue;
                }
            },
            _ => {
                i = symbol(src, i, diags);
                continue;
            }
        };
        out.push((tok, start..i));
    }
    out
}

/// Reports the `\` at `i`, which escapes no ASCII punctuation, and
/// returns where the tokens go on.
fn bad_escape(src: &str, i: usize, diags: &mut Vec<Diagnostic>) -> usize {
    let mut d = Diagnostic::error(i..i + 1, "`\\` escapes ASCII punctuation only");
    // A LaTeX habit: `\alpha` for `@alpha`.
    let word: String = src[i + 1..].chars().take_while(char::is_ascii_alphabetic).collect();
    if library::named(&word).is_some() {
        d = d.help(format!("write `@{word}`"));
    }
    diags.push(d);
    i + 1
}

/// Reports the character at `i`, not ASCII, which math writes by name,
/// and returns where the tokens go on.
fn symbol(src: &str, i: usize, diags: &mut Vec<Diagnostic>) -> usize {
    let ch = src[i..].chars().next().unwrap_or('\u{fffd}');
    let end = i + ch.len_utf8();
    let help = match library::spelling_of(ch) {
        Some(s) => format!("write `{s}`"),
        None => "put other characters in text: `\"…\"`".to_owned(),
    };
    diags.push(Diagnostic::error(i..end, "write symbols by name").help(help));
    end
}

fn digits(b: &[u8], mut i: usize) -> usize {
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    i
}

/// The text of `"…"` at `i` and the index after it, or `None` if unclosed.
fn text(src: &str, i: usize) -> Option<(String, usize)> {
    let mut out = String::new();
    let mut chars = src[i + 1..].char_indices();
    while let Some((j, c)) = chars.next() {
        match c {
            '"' => return Some((out, i + 1 + j + 1)),
            '\n' => return None,
            '\\' => match chars.next() {
                Some((_, e @ ('"' | '\\'))) => out.push(e),
                // Text ends on its line.
                Some((_, '\n')) => return None,
                Some((_, e)) => {
                    out.push('\\');
                    out.push(e);
                }
                None => return None,
            },
            _ => out.push(c),
        }
    }
    None
}
