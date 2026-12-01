use std::borrow::Cow;
use std::fmt;

/// Error returned by [`crate::parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError<E> {
    /// Invalid Python syntax at byte offset `offset`.
    Syntax {
        offset: usize,
        message: Cow<'static, str>,
    },
    /// Syntactically valid Python expression that is not an allowed literal
    /// (maps to `ValueError("malformed node or string ...")`).
    Malformed { offset: usize },
    /// Non-literal Python grammar construct (e.g. f-strings, comprehensions,
    /// indexing, non-`+/-` binary operators) that should be evaluated/rejected
    /// by falling back to CPython's `ast.literal_eval` to preserve exact
    /// version-specific `SyntaxError` vs `ValueError` semantics.
    NeedsFallback,
    /// Error returned by the [`crate::Builder`] implementation (e.g. Python
    /// `TypeError` for unhashable dict keys/set elements, `OverflowError`, or
    /// warning-as-error).
    Builder(E),
}

impl<E: fmt::Display> fmt::Display for ParseError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { offset, message } => {
                write!(f, "syntax error at byte {offset}: {message}")
            }
            Self::Malformed { offset } => {
                write!(f, "malformed literal at byte {offset}")
            }
            Self::NeedsFallback => write!(f, "unsupported expression requires Python fallback"),
            Self::Builder(err) => write!(f, "{err}"),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for ParseError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Builder(err) => Some(err),
            _ => None,
        }
    }
}

/// 1-based line and column information derived from a byte offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineCol<'a> {
    /// 1-based line number.
    pub lineno: usize,
    /// 1-based character column within `line_text` (matches Python `SyntaxError.offset`).
    pub col: usize,
    /// Slice of `input` corresponding to `lineno` (without trailing newline).
    pub line_text: &'a str,
}

/// Converts a byte offset in `input` to 1-based line/column coordinates,
/// handling `\n`, `\r\n`, and `\r` line endings.
pub fn offset_to_line_col(input: &str, offset: usize) -> LineCol<'_> {
    let clamped = snap_char_boundary(input, offset.min(input.len()));
    let bytes = input.as_bytes();
    let mut lineno = 1usize;
    let mut line_start = 0usize;
    let mut i = 0usize;

    while i < clamped {
        match bytes[i] {
            b'\n' => {
                lineno += 1;
                i += 1;
                line_start = i;
            }
            b'\r' => {
                lineno += 1;
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    if i + 1 < clamped {
                        i += 2;
                        line_start = i;
                    } else {
                        // Offset points between `\r` and `\n` on the previous line.
                        lineno -= 1;
                        break;
                    }
                } else {
                    i += 1;
                    line_start = i;
                }
            }
            _ => i += 1,
        }
    }

    let mut line_end = line_start;
    while line_end < bytes.len() && bytes[line_end] != b'\n' && bytes[line_end] != b'\r' {
        line_end += 1;
    }

    let line_text = &input[line_start..line_end];
    let col = input[line_start..clamped].chars().count() + 1;

    LineCol {
        lineno,
        col,
        line_text,
    }
}

fn snap_char_boundary(s: &str, mut idx: usize) -> usize {
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}
