use std::borrow::Cow;

use crate::builder::{Builder, WarningKind};
use crate::error::ParseError;
use crate::scan::find_byte;

/// Metadata for a single lexed string or bytes token before escape decoding or concatenation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StringPiece {
    pub is_bytes: bool,
    pub is_raw: bool,
    /// Byte offset of the opening token (for error/warning positions).
    pub token_offset: usize,
    /// Start byte offset of raw content (right after opening quote).
    pub content_start: usize,
    /// End byte offset of raw content (right at closing quote).
    pub content_end: usize,
    /// True if raw content contains `\` or `\r`.
    pub needs_decode: bool,
}

/// Decodes implicitly concatenated literals, which must be all `str` or all `bytes`.
#[inline]
pub(crate) fn decode_pieces<B: Builder>(
    input: &str,
    pieces: &[StringPiece],
    builder: &mut B,
) -> Result<B::Value, ParseError<B::Error>> {
    if pieces[0].is_bytes {
        decode_bytes_pieces(input, pieces, builder)
    } else {
        decode_str_pieces(input, pieces, builder)
    }
}

/// Decodes one or more implicitly concatenated string literals (`'a' "b"`) and builds via `B`.
fn decode_str_pieces<B: Builder>(
    input: &str,
    pieces: &[StringPiece],
    builder: &mut B,
) -> Result<B::Value, ParseError<B::Error>> {
    debug_assert!(!pieces.is_empty());

    // Zero-allocation fast path for a single unescaped piece without `\r`.
    if pieces.len() == 1 && !pieces[0].needs_decode {
        let p = pieces[0];
        return builder
            .str(&input[p.content_start..p.content_end])
            .map_err(ParseError::Builder);
    }

    let total_hint: usize = pieces
        .iter()
        .map(|p| p.content_end.saturating_sub(p.content_start))
        .sum();

    enum StrBuf {
        Utf8(String),
        Codepoints(Vec<u32>),
    }

    impl StrBuf {
        fn push_char(&mut self, c: char) {
            match self {
                Self::Utf8(s) => s.push(c),
                Self::Codepoints(v) => v.push(c as u32),
            }
        }

        fn push_str(&mut self, slice: &str) {
            match self {
                Self::Utf8(s) => s.push_str(slice),
                Self::Codepoints(v) => v.extend(slice.chars().map(|c| c as u32)),
            }
        }

        fn push_codepoint(&mut self, cp: u32) {
            if let Some(c) = char::from_u32(cp) {
                self.push_char(c);
            } else {
                // Lone UTF-16 surrogate (0xD800..=0xDFFF): promote once.
                match self {
                    Self::Utf8(s) => {
                        let mut cps: Vec<u32> = s.chars().map(|c| c as u32).collect();
                        cps.push(cp);
                        *self = Self::Codepoints(cps);
                    }
                    Self::Codepoints(v) => v.push(cp),
                }
            }
        }
    }

    let mut out = StrBuf::Utf8(String::with_capacity(total_hint));

    for &piece in pieces {
        let slice = &input[piece.content_start..piece.content_end];
        if !piece.needs_decode {
            out.push_str(slice);
            continue;
        }
        if piece.is_raw {
            decode_raw_str(slice, |s| out.push_str(s));
            continue;
        }

        let bytes = slice.as_bytes();
        let mut warned = false;
        let mut i = 0usize;
        while i < bytes.len() {
            let run_end = find_byte(bytes, i, [b'\\', b'\r'], false);
            if run_end > i {
                out.push_str(&slice[i..run_end]);
                i = run_end;
                continue;
            }
            if bytes[i] == b'\r' {
                out.push_char('\n');
                i += 1;
                if i < bytes.len() && bytes[i] == b'\n' {
                    i += 1;
                }
                continue;
            }

            let esc_offset = piece.content_start + i;
            i += 1;
            if i >= bytes.len() {
                return Err(ParseError::Syntax {
                    offset: esc_offset,
                    message: Cow::Borrowed("unterminated escape sequence"),
                });
            }

            match bytes[i] {
                b'\n' => i += 1,
                b'\r' => {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'\n' {
                        i += 1;
                    }
                }
                b'\\' => {
                    out.push_char('\\');
                    i += 1;
                }
                b'\'' => {
                    out.push_char('\'');
                    i += 1;
                }
                b'"' => {
                    out.push_char('"');
                    i += 1;
                }
                b'a' => {
                    out.push_char('\x07');
                    i += 1;
                }
                b'b' => {
                    out.push_char('\x08');
                    i += 1;
                }
                b'f' => {
                    out.push_char('\x0c');
                    i += 1;
                }
                b'n' => {
                    out.push_char('\n');
                    i += 1;
                }
                b'r' => {
                    out.push_char('\r');
                    i += 1;
                }
                b't' => {
                    out.push_char('\t');
                    i += 1;
                }
                b'v' => {
                    out.push_char('\x0b');
                    i += 1;
                }
                b'0'..=b'7' => {
                    let (val, consumed) = read_octal(&bytes[i..]);
                    i += consumed;
                    if val > 0o377 && !warned {
                        warned = true;
                        builder.warn(WarningKind::InvalidOctalEscape(val), esc_offset);
                    }
                    out.push_codepoint(u32::from(val));
                }
                b'x' => {
                    i += 1;
                    let cp = read_hex_exact(&bytes[i..], 2, esc_offset, "\\x")?;
                    i += 2;
                    out.push_codepoint(cp);
                }
                b'u' => {
                    i += 1;
                    let cp = read_hex_exact(&bytes[i..], 4, esc_offset, "\\u")?;
                    i += 4;
                    out.push_codepoint(cp);
                }
                b'U' => {
                    i += 1;
                    let cp = read_hex_exact(&bytes[i..], 8, esc_offset, "\\U")?;
                    i += 8;
                    if cp > 0x10_FFFF {
                        return Err(ParseError::Syntax {
                            offset: esc_offset,
                            message: Cow::Borrowed(
                                "(unicode error) 'unicodeescape' codec can't decode bytes: illegal Unicode character",
                            ),
                        });
                    }
                    out.push_codepoint(cp);
                }
                b'N' => {
                    i += 1;
                    if i >= bytes.len() || bytes[i] != b'{' {
                        return Err(ParseError::Syntax {
                            offset: esc_offset,
                            message: Cow::Borrowed(
                                "(unicode error) 'unicodeescape' codec can't decode bytes: malformed \\N character escape",
                            ),
                        });
                    }
                    i += 1;
                    let name_start = i;
                    while i < bytes.len() && bytes[i] != b'}' {
                        i += 1;
                    }
                    if i >= bytes.len() || i == name_start {
                        return Err(ParseError::Syntax {
                            offset: esc_offset,
                            message: Cow::Borrowed(
                                "(unicode error) 'unicodeescape' codec can't decode bytes: malformed \\N character escape",
                            ),
                        });
                    }
                    let name = &slice[name_start..i];
                    i += 1; // skip '}'
                    let ch = builder
                        .lookup_unicode_name(name)
                        .map_err(ParseError::Builder)?
                        .ok_or_else(|| ParseError::Syntax {
                            offset: esc_offset,
                            message: Cow::Borrowed(
                                "(unicode error) 'unicodeescape' codec can't decode bytes: unknown Unicode character name",
                            ),
                        })?;
                    out.push_char(ch);
                }
                _ => {
                    let ch = slice[i..].chars().next().unwrap();
                    // CPython does not warn about a backslash before a non-ASCII character.
                    if ch.is_ascii() && !warned {
                        warned = true;
                        builder.warn(WarningKind::InvalidEscape(ch), esc_offset);
                    }
                    out.push_char('\\');
                    out.push_char(ch);
                    i += ch.len_utf8();
                }
            }
        }
    }

    match out {
        StrBuf::Utf8(s) => builder.str(&s).map_err(ParseError::Builder),
        StrBuf::Codepoints(cps) => builder.str_codepoints(&cps).map_err(ParseError::Builder),
    }
}

/// Decodes one or more implicitly concatenated bytes literals (`b'a' b"b"`) and builds via `B`.
fn decode_bytes_pieces<B: Builder>(
    input: &str,
    pieces: &[StringPiece],
    builder: &mut B,
) -> Result<B::Value, ParseError<B::Error>> {
    debug_assert!(!pieces.is_empty());

    // Zero-allocation fast path for a single unescaped ASCII bytes piece without `\r`.
    if pieces.len() == 1 && !pieces[0].needs_decode {
        let p = pieces[0];
        return builder
            .bytes(&input.as_bytes()[p.content_start..p.content_end])
            .map_err(ParseError::Builder);
    }

    let total_hint: usize = pieces
        .iter()
        .map(|p| p.content_end.saturating_sub(p.content_start))
        .sum();
    let mut out = Vec::with_capacity(total_hint);

    for &piece in pieces {
        let bytes = &input.as_bytes()[piece.content_start..piece.content_end];
        if !piece.needs_decode {
            out.extend_from_slice(bytes);
            continue;
        }
        if piece.is_raw {
            decode_raw_bytes(bytes, &mut out);
            continue;
        }

        let mut warned = false;
        let mut i = 0usize;
        while i < bytes.len() {
            let run_end = find_byte(bytes, i, [b'\\', b'\r'], false);
            if run_end > i {
                out.extend_from_slice(&bytes[i..run_end]);
                i = run_end;
                continue;
            }
            if bytes[i] == b'\r' {
                out.push(b'\n');
                i += 1;
                if i < bytes.len() && bytes[i] == b'\n' {
                    i += 1;
                }
                continue;
            }

            let esc_offset = piece.content_start + i;
            i += 1;
            if i >= bytes.len() {
                return Err(ParseError::Syntax {
                    offset: esc_offset,
                    message: Cow::Borrowed("unterminated escape sequence"),
                });
            }

            match bytes[i] {
                b'\n' => i += 1,
                b'\r' => {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'\n' {
                        i += 1;
                    }
                }
                b'\\' => {
                    out.push(b'\\');
                    i += 1;
                }
                b'\'' => {
                    out.push(b'\'');
                    i += 1;
                }
                b'"' => {
                    out.push(b'"');
                    i += 1;
                }
                b'a' => {
                    out.push(0x07);
                    i += 1;
                }
                b'b' => {
                    out.push(0x08);
                    i += 1;
                }
                b'f' => {
                    out.push(0x0c);
                    i += 1;
                }
                b'n' => {
                    out.push(b'\n');
                    i += 1;
                }
                b'r' => {
                    out.push(b'\r');
                    i += 1;
                }
                b't' => {
                    out.push(b'\t');
                    i += 1;
                }
                b'v' => {
                    out.push(0x0b);
                    i += 1;
                }
                b'0'..=b'7' => {
                    let (val, consumed) = read_octal(&bytes[i..]);
                    i += consumed;
                    if val > 0o377 && !warned {
                        warned = true;
                        builder.warn(WarningKind::InvalidOctalEscape(val), esc_offset);
                    }
                    out.push((val & 0xff) as u8);
                }
                b'x' => {
                    i += 1;
                    let cp = read_hex_exact(&bytes[i..], 2, esc_offset, "\\x")?;
                    i += 2;
                    out.push(cp as u8);
                }
                other => {
                    // In bytes literals, \u, \U, \N, and unknown escapes keep `\` + char
                    // and emit an invalid escape warning.
                    if !warned {
                        warned = true;
                        builder.warn(WarningKind::InvalidEscape(char::from(other)), esc_offset);
                    }
                    out.push(b'\\');
                    out.push(other);
                    i += 1;
                }
            }
        }
    }

    builder.bytes(&out).map_err(ParseError::Builder)
}

fn decode_raw_str(slice: &str, mut emit: impl FnMut(&str)) {
    let bytes = slice.as_bytes();
    let mut chunk_start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            if chunk_start < i {
                emit(&slice[chunk_start..i]);
            }
            emit("\n");
            i += 1;
            if i < bytes.len() && bytes[i] == b'\n' {
                i += 1;
            }
            chunk_start = i;
        } else {
            i += 1;
        }
    }
    if chunk_start < bytes.len() {
        emit(&slice[chunk_start..]);
    }
}

fn decode_raw_bytes(bytes: &[u8], out: &mut Vec<u8>) {
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            out.push(b'\n');
            i += 1;
            if i < bytes.len() && bytes[i] == b'\n' {
                i += 1;
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
}

#[inline]
fn read_octal(bytes: &[u8]) -> (u16, usize) {
    let mut val = 0u16;
    let mut count = 0usize;
    while count < 3 && count < bytes.len() && (b'0'..=b'7').contains(&bytes[count]) {
        val = val * 8 + u16::from(bytes[count] - b'0');
        count += 1;
    }
    (val, count)
}

fn read_hex_exact<E>(
    bytes: &[u8],
    len: usize,
    offset: usize,
    prefix: &str,
) -> Result<u32, ParseError<E>> {
    if bytes.len() < len {
        return Err(ParseError::Syntax {
            offset,
            message: Cow::Owned(format!(
                "(unicode error) 'unicodeescape' codec can't decode bytes: truncated {prefix} escape"
            )),
        });
    }
    let mut val = 0u32;
    for &b in &bytes[..len] {
        let d = match b {
            b'0'..=b'9' => u32::from(b - b'0'),
            b'a'..=b'f' => u32::from(b - b'a' + 10),
            b'A'..=b'F' => u32::from(b - b'A' + 10),
            _ => {
                return Err(ParseError::Syntax {
                    offset,
                    message: Cow::Owned(format!(
                        "(unicode error) 'unicodeescape' codec can't decode bytes: truncated {prefix} escape"
                    )),
                });
            }
        };
        val = (val << 4) | d;
    }
    Ok(val)
}
