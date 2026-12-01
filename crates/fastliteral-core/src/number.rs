use std::borrow::Cow;

use crate::builder::Builder;
use crate::error::ParseError;

/// Parsed numeric literal kind before unary/binary combination.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum NumericKind {
    /// Positive or zero decimal/prefixed integer, with optional `f64` hint for fast complex math.
    Int { f64_hint: Option<f64> },
    /// Floating-point literal value.
    Float(f64),
    /// Pure imaginary literal value (without real component).
    Imag(f64),
}

/// Validates and parses a Python numeric literal slice (unsigned) and builds its value via `B`.
///
/// When `negative_int` is true and the token is an integer literal, builds `-value` directly
/// (avoiding an intermediate positive allocation).
pub(crate) fn parse_number<B: Builder>(
    raw: &str,
    offset: usize,
    negative_int: bool,
    builder: &mut B,
) -> Result<(B::Value, NumericKind), ParseError<B::Error>> {
    let bytes = raw.as_bytes();
    debug_assert!(!bytes.is_empty());

    // Check for base prefix: 0b, 0o, 0x
    if bytes.len() >= 2 && bytes[0] == b'0' {
        match bytes[1] {
            b'x' | b'X' => return parse_prefixed_int(raw, offset, 16, negative_int, builder),
            b'o' | b'O' => return parse_prefixed_int(raw, offset, 8, negative_int, builder),
            b'b' | b'B' => return parse_prefixed_int(raw, offset, 2, negative_int, builder),
            _ => {}
        }
    }

    // Check if float or imaginary vs decimal int.
    let last = bytes[bytes.len() - 1];
    let is_imag = last == b'j' || last == b'J';
    let body = if is_imag { &raw[..raw.len() - 1] } else { raw };
    let is_float = body
        .as_bytes()
        .iter()
        .any(|&b| matches!(b, b'.' | b'e' | b'E'));

    if is_imag {
        let imag = parse_float_or_imag_digits(body, offset, true)?;
        let val = builder.complex(0.0, imag).map_err(ParseError::Builder)?;
        return Ok((val, NumericKind::Imag(imag)));
    }

    if is_float {
        let f = parse_float_or_imag_digits(body, offset, false)?;
        let val = builder.float(f).map_err(ParseError::Builder)?;
        return Ok((val, NumericKind::Float(f)));
    }

    parse_decimal_int(raw, offset, negative_int, builder)
}

fn parse_prefixed_int<B: Builder>(
    raw: &str,
    offset: usize,
    radix: u32,
    negative: bool,
    builder: &mut B,
) -> Result<(B::Value, NumericKind), ParseError<B::Error>> {
    let digits = &raw[2..];
    let bytes = digits.as_bytes();
    let label = match radix {
        16 => "invalid hexadecimal literal",
        8 => "invalid octal literal",
        2 => "invalid binary literal",
        _ => "invalid literal",
    };

    if bytes.is_empty() {
        return Err(ParseError::Syntax {
            offset,
            message: Cow::Borrowed(label),
        });
    }

    // Leading underscore right after prefix (e.g. `0x_f`) IS allowed in Python;
    // trailing underscore or consecutive `__` is forbidden.
    let mut prev_underscore = false;
    let mut digit_count = 0usize;
    let mut has_underscores = false;

    for &b in bytes {
        if b == b'_' {
            if prev_underscore {
                return Err(ParseError::Syntax {
                    offset,
                    message: Cow::Borrowed(label),
                });
            }
            prev_underscore = true;
            has_underscores = true;
        } else if is_digit_in_radix(b, radix) {
            prev_underscore = false;
            digit_count += 1;
        } else {
            return Err(ParseError::Syntax {
                offset,
                message: Cow::Borrowed(label),
            });
        }
    }

    if prev_underscore || digit_count == 0 {
        return Err(ParseError::Syntax {
            offset,
            message: Cow::Borrowed(label),
        });
    }

    // Fast path into u64 when guaranteed not to overflow u64:
    // hex: <= 16 digits, oct: <= 21 digits, bin: <= 64 digits.
    let fits_u64 = match radix {
        16 => digit_count <= 16,
        8 => digit_count <= 21,
        2 => digit_count <= 64,
        _ => false,
    };

    if fits_u64 {
        let mut acc: u64 = 0;
        for &b in bytes {
            if b == b'_' {
                continue;
            }
            let d = digit_val(b) as u64;
            acc = acc * (radix as u64) + d;
        }
        return finish_u64_int(acc, negative, builder);
    }

    let val = builder
        .int_big(digits, radix, negative, has_underscores)
        .map_err(ParseError::Builder)?;
    Ok((val, NumericKind::Int { f64_hint: None }))
}

fn parse_decimal_int<B: Builder>(
    raw: &str,
    offset: usize,
    negative: bool,
    builder: &mut B,
) -> Result<(B::Value, NumericKind), ParseError<B::Error>> {
    let bytes = raw.as_bytes();
    if bytes.is_empty() || bytes[0] == b'_' || bytes[bytes.len() - 1] == b'_' {
        return Err(ParseError::Syntax {
            offset,
            message: Cow::Borrowed("invalid decimal literal"),
        });
    }

    let starts_with_zero = bytes[0] == b'0';
    let mut prev_underscore = false;
    let mut has_underscores = false;
    let mut digit_count = 0usize;
    let mut any_nonzero = false;

    for &b in bytes {
        if b == b'_' {
            if prev_underscore {
                return Err(ParseError::Syntax {
                    offset,
                    message: Cow::Borrowed("invalid decimal literal"),
                });
            }
            prev_underscore = true;
            has_underscores = true;
        } else if b.is_ascii_digit() {
            prev_underscore = false;
            digit_count += 1;
            if b != b'0' {
                any_nonzero = true;
            }
        } else {
            return Err(ParseError::Syntax {
                offset,
                message: Cow::Borrowed("invalid decimal literal"),
            });
        }
    }

    if starts_with_zero && any_nonzero {
        return Err(ParseError::Syntax {
            offset,
            message: Cow::Borrowed(
                "leading zeros in decimal integer literals are not permitted; use an 0o prefix for octal integers",
            ),
        });
    }

    // All-zero decimal literals (including `"0" * 5000`) always evaluate to `0`
    // and never trigger CPython's `int_max_str_digits` limit.
    if !any_nonzero {
        let val = builder.int_i64(0).map_err(ParseError::Builder)?;
        return Ok((
            val,
            NumericKind::Int {
                f64_hint: Some(0.0),
            },
        ));
    }

    // Fast path: <= 19 decimal digits (always fits in u64 since max u64 is 18_446_744_073_709_551_615 = 20 digits).
    if digit_count <= 19 {
        let mut acc: u64 = 0;
        for &b in bytes {
            if b == b'_' {
                continue;
            }
            acc = acc * 10 + u64::from(b - b'0');
        }
        return finish_u64_int(acc, negative, builder);
    }

    // Check CPython's sys.get_int_max_str_digits() threshold (>= 640 digits).
    if digit_count >= 640 {
        let limit = builder.int_max_str_digits().map_err(ParseError::Builder)?;
        if limit > 0 && digit_count > limit {
            return Err(ParseError::Syntax {
                offset,
                message: Cow::Owned(format!(
                    "Exceeds the limit ({limit} digits) for integer string conversion: value has {digit_count} digits; use sys.set_int_max_str_digits() to increase the limit"
                )),
            });
        }
    }

    let val = builder
        .int_big(raw, 10, negative, has_underscores)
        .map_err(ParseError::Builder)?;
    Ok((val, NumericKind::Int { f64_hint: None }))
}

fn finish_u64_int<B: Builder>(
    acc: u64,
    negative: bool,
    builder: &mut B,
) -> Result<(B::Value, NumericKind), ParseError<B::Error>> {
    if !negative {
        let f = acc as f64;
        let val = if let Ok(i) = i64::try_from(acc) {
            builder.int_i64(i)
        } else {
            builder.int_u64(acc)
        }
        .map_err(ParseError::Builder)?;
        return Ok((val, NumericKind::Int { f64_hint: Some(f) }));
    }

    if acc <= (i64::MAX as u64) {
        let signed = -(acc as i64);
        let val = builder.int_i64(signed).map_err(ParseError::Builder)?;
        return Ok((
            val,
            NumericKind::Int {
                f64_hint: Some(signed as f64),
            },
        ));
    }
    if acc == (i64::MAX as u64) + 1 {
        let val = builder.int_i64(i64::MIN).map_err(ParseError::Builder)?;
        return Ok((
            val,
            NumericKind::Int {
                f64_hint: Some(i64::MIN as f64),
            },
        ));
    }

    // Negative value whose magnitude is between 2^63 + 1 and u64::MAX.
    let s = acc.to_string();
    let f = -(acc as f64);
    let val = builder
        .int_big(&s, 10, true, false)
        .map_err(ParseError::Builder)?;
    Ok((val, NumericKind::Int { f64_hint: Some(f) }))
}

fn parse_float_or_imag_digits<E>(
    raw: &str,
    offset: usize,
    is_imag: bool,
) -> Result<f64, ParseError<E>> {
    let err_msg = if is_imag {
        "invalid imaginary literal"
    } else {
        "invalid decimal literal"
    };
    let bytes = raw.as_bytes();
    if bytes.is_empty() {
        return Err(ParseError::Syntax {
            offset,
            message: Cow::Borrowed(err_msg),
        });
    }

    let mut i = 0usize;
    let mut has_underscores = false;
    let mut has_int_digits = false;

    if i < bytes.len() && bytes[i].is_ascii_digit() {
        has_int_digits = true;
        let (next, u) = scan_dec_segment(bytes, i).ok_or(ParseError::Syntax {
            offset,
            message: Cow::Borrowed(err_msg),
        })?;
        i = next;
        has_underscores |= u;
    }

    let mut has_frac_digits = false;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        if i < bytes.len() && bytes[i].is_ascii_digit() {
            has_frac_digits = true;
            let (next, u) = scan_dec_segment(bytes, i).ok_or(ParseError::Syntax {
                offset,
                message: Cow::Borrowed(err_msg),
            })?;
            i = next;
            has_underscores |= u;
        } else if i < bytes.len() && bytes[i] == b'_' {
            return Err(ParseError::Syntax {
                offset,
                message: Cow::Borrowed(err_msg),
            });
        }
    }

    if !has_int_digits && !has_frac_digits {
        return Err(ParseError::Syntax {
            offset,
            message: Cow::Borrowed(err_msg),
        });
    }

    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        if i >= bytes.len() || !bytes[i].is_ascii_digit() {
            return Err(ParseError::Syntax {
                offset,
                message: Cow::Borrowed(err_msg),
            });
        }
        let (next, u) = scan_dec_segment(bytes, i).ok_or(ParseError::Syntax {
            offset,
            message: Cow::Borrowed(err_msg),
        })?;
        i = next;
        has_underscores |= u;
    }

    if i != bytes.len() {
        return Err(ParseError::Syntax {
            offset,
            message: Cow::Borrowed(err_msg),
        });
    }

    if !has_underscores {
        raw.parse::<f64>().map_err(|_| ParseError::Syntax {
            offset,
            message: Cow::Borrowed(err_msg),
        })
    } else if bytes.len() <= 64 {
        let mut buf = [0u8; 64];
        let mut n = 0usize;
        for &b in bytes {
            if b != b'_' {
                buf[n] = b;
                n += 1;
            }
        }
        let cleaned = std::str::from_utf8(&buf[..n]).map_err(|_| ParseError::Syntax {
            offset,
            message: Cow::Borrowed(err_msg),
        })?;
        cleaned.parse::<f64>().map_err(|_| ParseError::Syntax {
            offset,
            message: Cow::Borrowed(err_msg),
        })
    } else {
        let cleaned: String = raw.chars().filter(|&c| c != '_').collect();
        cleaned.parse::<f64>().map_err(|_| ParseError::Syntax {
            offset,
            message: Cow::Borrowed(err_msg),
        })
    }
}

/// Scans `[0-9](_?[0-9])*`, returning `None` if underscores are malformed (consecutive `__` or trailing `_`).
fn scan_dec_segment(bytes: &[u8], start: usize) -> Option<(usize, bool)> {
    debug_assert!(bytes[start].is_ascii_digit());
    let mut i = start;
    let mut prev_underscore = false;
    let mut has_underscores = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() {
            prev_underscore = false;
            i += 1;
        } else if b == b'_' {
            if prev_underscore {
                return None;
            }
            prev_underscore = true;
            has_underscores = true;
            i += 1;
        } else {
            break;
        }
    }
    if prev_underscore {
        return None;
    }
    Some((i, has_underscores))
}

#[inline]
fn is_digit_in_radix(b: u8, radix: u32) -> bool {
    match radix {
        2 => b == b'0' || b == b'1',
        8 => (b'0'..=b'7').contains(&b),
        16 => b.is_ascii_hexdigit(),
        _ => b.is_ascii_digit(),
    }
}

#[inline]
fn digit_val(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}
