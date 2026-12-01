use std::borrow::Cow;

use crate::error::ParseError;
use crate::string::StringPiece;

/// Maximum nesting depth for `(`, `[`, and `{` matching CPython (`PAR_MAXDEPTH = 200`).
pub const MAX_PAREN_DEPTH: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenKind<'a> {
    Int(&'a str),
    Float(&'a str),
    Imag(&'a str),
    String(StringPiece),
    FString,
    True,
    False,
    None,
    Set,
    Ellipsis,
    Ident(&'a str),
    Plus,
    Minus,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Colon,
    Newline,
    Semicolon,
    Star,
    DoubleStar,
    Dot,
    Assign,
    ExprOp,
    Eof,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token<'a> {
    pub kind: TokenKind<'a>,
    pub offset: usize,
}

pub(crate) struct Lexer<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
    paren_depth: usize,
    /// True after emitting a line break at `paren_depth == 0` until a non-blank line begins.
    at_line_start: bool,
    /// True once a non-newline token has been emitted on the current logical line.
    emitted_token_on_line: bool,
}

impl<'a> Lexer<'a> {
    pub(crate) fn new<E>(input: &'a str) -> Result<Self, ParseError<E>> {
        // Check for NUL bytes up front (allows Rust's byte-slice search auto-vectorization).
        if let Some(pos) = input.as_bytes().iter().position(|&b| b == 0) {
            return Err(ParseError::Syntax {
                offset: pos,
                message: Cow::Borrowed("source code string cannot contain null bytes"),
            });
        }

        // Mirror `ast.literal_eval`: `node_or_string.lstrip(" \t")`.
        let bytes = input.as_bytes();
        let mut pos = 0usize;
        while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
            pos += 1;
        }

        Ok(Self {
            input,
            bytes,
            pos,
            paren_depth: 0,
            at_line_start: false,
            emitted_token_on_line: false,
        })
    }

    pub(crate) fn next_token<E>(&mut self) -> Result<Token<'a>, ParseError<E>> {
        let tok = self.next_token_inner()?;
        if tok.kind == TokenKind::Newline {
            self.emitted_token_on_line = false;
        } else if tok.kind != TokenKind::Eof {
            self.emitted_token_on_line = true;
        }
        Ok(tok)
    }

    fn next_token_inner<E>(&mut self) -> Result<Token<'a>, ParseError<E>> {
        loop {
            if self.at_line_start && self.paren_depth == 0 {
                let indent_start = self.pos;
                let mut saw_indent_ws = false;
                while self.pos < self.bytes.len() {
                    match self.bytes[self.pos] {
                        b' ' | b'\t' => {
                            saw_indent_ws = true;
                            self.pos += 1;
                        }
                        b'\x0c' => {
                            self.pos += 1;
                        }
                        _ => break,
                    }
                }
                if self.pos >= self.bytes.len() {
                    if saw_indent_ws {
                        return Err(ParseError::NeedsFallback);
                    }
                    self.at_line_start = false;
                    return Ok(Token {
                        kind: TokenKind::Eof,
                        offset: self.pos,
                    });
                }
                match self.bytes[self.pos] {
                    b'\n' => {
                        self.pos += 1;
                        continue;
                    }
                    b'\r' => {
                        self.pos += 1;
                        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'\n' {
                            self.pos += 1;
                        }
                        continue;
                    }
                    b'#' => {
                        while self.pos < self.bytes.len()
                            && self.bytes[self.pos] != b'\n'
                            && self.bytes[self.pos] != b'\r'
                        {
                            self.pos += 1;
                        }
                        if self.pos >= self.bytes.len() {
                            if saw_indent_ws {
                                return Err(ParseError::NeedsFallback);
                            }
                            self.at_line_start = false;
                            return Ok(Token {
                                kind: TokenKind::Eof,
                                offset: self.pos,
                            });
                        }
                        // Line-end will be consumed on next iteration.
                        continue;
                    }
                    _ => {
                        if saw_indent_ws {
                            return Err(ParseError::Syntax {
                                offset: indent_start,
                                message: Cow::Borrowed("unexpected indent"),
                            });
                        }
                        self.at_line_start = false;
                    }
                }
            }

            // Skip horizontal whitespace (space, tab, form-feed), comments, and line continuations.
            while self.pos < self.bytes.len() {
                match self.bytes[self.pos] {
                    b' ' | b'\t' | b'\x0c' => self.pos += 1,
                    b'#' => {
                        while self.pos < self.bytes.len()
                            && self.bytes[self.pos] != b'\n'
                            && self.bytes[self.pos] != b'\r'
                        {
                            self.pos += 1;
                        }
                    }
                    b'\\' => {
                        let slash_pos = self.pos;
                        self.pos += 1;
                        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'\n' {
                            self.pos += 1;
                        } else if self.pos < self.bytes.len() && self.bytes[self.pos] == b'\r' {
                            self.pos += 1;
                            if self.pos < self.bytes.len() && self.bytes[self.pos] == b'\n' {
                                self.pos += 1;
                            }
                        } else {
                            return Err(ParseError::Syntax {
                                offset: slash_pos,
                                message: Cow::Borrowed(
                                    "unexpected character after line continuation character",
                                ),
                            });
                        }
                        if !self.emitted_token_on_line && self.paren_depth == 0 {
                            self.at_line_start = true;
                            break;
                        }
                    }
                    _ => break,
                }
            }

            if self.at_line_start && self.paren_depth == 0 {
                continue;
            }

            if self.pos >= self.bytes.len() {
                return Ok(Token {
                    kind: TokenKind::Eof,
                    offset: self.pos,
                });
            }

            let start = self.pos;
            let b = self.bytes[start];

            match b {
                b'\n' => {
                    self.pos += 1;
                    if self.paren_depth == 0 {
                        self.at_line_start = true;
                        return Ok(Token {
                            kind: TokenKind::Newline,
                            offset: start,
                        });
                    }
                }
                b'\r' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b'\n' {
                        self.pos += 1;
                    }
                    if self.paren_depth == 0 {
                        self.at_line_start = true;
                        return Ok(Token {
                            kind: TokenKind::Newline,
                            offset: start,
                        });
                    }
                }
                b'+' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b'=' {
                        self.pos += 1;
                        return Ok(Token {
                            kind: TokenKind::Assign,
                            offset: start,
                        });
                    }
                    return Ok(Token {
                        kind: TokenKind::Plus,
                        offset: start,
                    });
                }
                b'-' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len()
                        && (self.bytes[self.pos] == b'=' || self.bytes[self.pos] == b'>')
                    {
                        self.pos += 1;
                        return Ok(Token {
                            kind: TokenKind::Assign,
                            offset: start,
                        });
                    }
                    return Ok(Token {
                        kind: TokenKind::Minus,
                        offset: start,
                    });
                }
                b'(' => {
                    self.pos += 1;
                    self.push_paren(start)?;
                    return Ok(Token {
                        kind: TokenKind::LParen,
                        offset: start,
                    });
                }
                b')' => {
                    self.pos += 1;
                    self.paren_depth = self.paren_depth.saturating_sub(1);
                    return Ok(Token {
                        kind: TokenKind::RParen,
                        offset: start,
                    });
                }
                b'[' => {
                    self.pos += 1;
                    self.push_paren(start)?;
                    return Ok(Token {
                        kind: TokenKind::LBracket,
                        offset: start,
                    });
                }
                b']' => {
                    self.pos += 1;
                    self.paren_depth = self.paren_depth.saturating_sub(1);
                    return Ok(Token {
                        kind: TokenKind::RBracket,
                        offset: start,
                    });
                }
                b'{' => {
                    self.pos += 1;
                    self.push_paren(start)?;
                    return Ok(Token {
                        kind: TokenKind::LBrace,
                        offset: start,
                    });
                }
                b'}' => {
                    self.pos += 1;
                    self.paren_depth = self.paren_depth.saturating_sub(1);
                    return Ok(Token {
                        kind: TokenKind::RBrace,
                        offset: start,
                    });
                }
                b',' => {
                    self.pos += 1;
                    return Ok(Token {
                        kind: TokenKind::Comma,
                        offset: start,
                    });
                }
                b':' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b'=' {
                        self.pos += 1;
                        return Ok(Token {
                            kind: TokenKind::ExprOp,
                            offset: start,
                        });
                    }
                    return Ok(Token {
                        kind: TokenKind::Colon,
                        offset: start,
                    });
                }
                b';' => {
                    self.pos += 1;
                    return Ok(Token {
                        kind: TokenKind::Semicolon,
                        offset: start,
                    });
                }
                b'\'' | b'"' => {
                    return self.scan_string(start, false, false, false);
                }
                b'.' => {
                    if self.bytes[start..].starts_with(b"...") {
                        self.pos += 3;
                        return Ok(Token {
                            kind: TokenKind::Ellipsis,
                            offset: start,
                        });
                    }
                    if start + 1 < self.bytes.len() && self.bytes[start + 1].is_ascii_digit() {
                        return self.scan_number(start, true);
                    }
                    self.pos += 1;
                    return Ok(Token {
                        kind: TokenKind::Dot,
                        offset: start,
                    });
                }
                b'0'..=b'9' => {
                    return self.scan_number(start, false);
                }
                b'*' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b'*' {
                        self.pos += 1;
                        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'=' {
                            self.pos += 1;
                            return Ok(Token {
                                kind: TokenKind::Assign,
                                offset: start,
                            });
                        }
                        return Ok(Token {
                            kind: TokenKind::DoubleStar,
                            offset: start,
                        });
                    }
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b'=' {
                        self.pos += 1;
                        return Ok(Token {
                            kind: TokenKind::Assign,
                            offset: start,
                        });
                    }
                    return Ok(Token {
                        kind: TokenKind::Star,
                        offset: start,
                    });
                }
                b'=' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b'=' {
                        self.pos += 1;
                        return Ok(Token {
                            kind: TokenKind::ExprOp,
                            offset: start,
                        });
                    }
                    return Ok(Token {
                        kind: TokenKind::Assign,
                        offset: start,
                    });
                }
                b'!' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b'=' {
                        self.pos += 1;
                        return Ok(Token {
                            kind: TokenKind::ExprOp,
                            offset: start,
                        });
                    }
                    return Err(ParseError::Syntax {
                        offset: start,
                        message: Cow::Borrowed("invalid syntax"),
                    });
                }
                b'<' | b'>' | b'/' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b {
                        self.pos += 1;
                    }
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b'=' {
                        self.pos += 1;
                        // `<=`, `>=`, `//=` (`//=` is Assign, `<<=`/`>>=` are Assign, `<=`/`>=` are ExprOp)
                        let two_char = self.pos - start == 2;
                        return Ok(Token {
                            kind: if two_char && b != b'/' {
                                TokenKind::ExprOp
                            } else {
                                TokenKind::Assign
                            },
                            offset: start,
                        });
                    }
                    return Ok(Token {
                        kind: TokenKind::ExprOp,
                        offset: start,
                    });
                }
                b'%' | b'@' | b'&' | b'|' | b'^' => {
                    self.pos += 1;
                    if self.pos < self.bytes.len() && self.bytes[self.pos] == b'=' {
                        self.pos += 1;
                        return Ok(Token {
                            kind: TokenKind::Assign,
                            offset: start,
                        });
                    }
                    return Ok(Token {
                        kind: TokenKind::ExprOp,
                        offset: start,
                    });
                }
                b'~' => {
                    self.pos += 1;
                    return Ok(Token {
                        kind: TokenKind::ExprOp,
                        offset: start,
                    });
                }
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                    return self.scan_ident_or_prefixed_string(start);
                }
                0x80..=0xff => {
                    // Non-ASCII characters outside strings/comments are either Unicode
                    // identifiers (ValueError) or invalid non-printable/whitespace (SyntaxError).
                    return Err(ParseError::NeedsFallback);
                }
                _ => {
                    return Err(ParseError::Syntax {
                        offset: start,
                        message: Cow::Borrowed("invalid syntax"),
                    });
                }
            }
        }
    }

    #[inline]
    fn push_paren<E>(&mut self, offset: usize) -> Result<(), ParseError<E>> {
        if self.paren_depth >= MAX_PAREN_DEPTH {
            return Err(ParseError::Syntax {
                offset,
                message: Cow::Borrowed("too many nested parentheses"),
            });
        }
        self.paren_depth += 1;
        Ok(())
    }

    fn scan_ident_or_prefixed_string<E>(
        &mut self,
        start: usize,
    ) -> Result<Token<'a>, ParseError<E>> {
        let mut i = start + 1;
        while i < self.bytes.len()
            && (self.bytes[i].is_ascii_alphanumeric() || self.bytes[i] == b'_')
        {
            i += 1;
        }
        // Check if identifier continues with non-ASCII Unicode letters/digits.
        if i < self.bytes.len() && self.bytes[i] >= 0x80 {
            return Err(ParseError::NeedsFallback);
        }

        let ident = &self.input[start..i];

        if i < self.bytes.len() && (self.bytes[i] == b'\'' || self.bytes[i] == b'"') {
            match ident.len() {
                1 => match ident.as_bytes()[0] | 0x20 {
                    b'r' => {
                        self.pos = i;
                        return self.scan_string(start, false, true, false);
                    }
                    b'u' => {
                        self.pos = i;
                        return self.scan_string(start, false, false, false);
                    }
                    b'b' => {
                        self.pos = i;
                        return self.scan_string(start, true, false, false);
                    }
                    b'f' | b't' => {
                        self.pos = i;
                        return self.scan_string(start, false, false, true);
                    }
                    _ => {}
                },
                2 => {
                    let b0 = ident.as_bytes()[0] | 0x20;
                    let b1 = ident.as_bytes()[1] | 0x20;
                    match (b0, b1) {
                        (b'r', b'b') | (b'b', b'r') => {
                            self.pos = i;
                            return self.scan_string(start, true, true, false);
                        }
                        (b'r', b'f') | (b'f', b'r') | (b'r', b't') | (b't', b'r') => {
                            self.pos = i;
                            return self.scan_string(start, false, true, true);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        self.pos = i;
        let kind = match ident {
            "True" => TokenKind::True,
            "False" => TokenKind::False,
            "None" => TokenKind::None,
            "set" => TokenKind::Set,
            _ => TokenKind::Ident(ident),
        };
        Ok(Token {
            kind,
            offset: start,
        })
    }

    fn scan_string<E>(
        &mut self,
        token_offset: usize,
        is_bytes: bool,
        is_raw: bool,
        is_fstring: bool,
    ) -> Result<Token<'a>, ParseError<E>> {
        if is_fstring {
            return Err(ParseError::NeedsFallback);
        }

        let quote = self.bytes[self.pos];
        let is_triple = self.pos + 2 < self.bytes.len()
            && self.bytes[self.pos + 1] == quote
            && self.bytes[self.pos + 2] == quote;

        let delim_len = if is_triple { 3 } else { 1 };
        self.pos += delim_len;
        let content_start = self.pos;
        let mut has_backslash = false;
        let mut has_cr = false;

        if is_triple {
            loop {
                if self.pos >= self.bytes.len() {
                    return Err(ParseError::Syntax {
                        offset: token_offset,
                        message: Cow::Borrowed("unterminated triple-quoted string literal"),
                    });
                }
                let b = self.bytes[self.pos];
                if b == quote
                    && self.pos + 2 < self.bytes.len()
                    && self.bytes[self.pos + 1] == quote
                    && self.bytes[self.pos + 2] == quote
                {
                    let content_end = self.pos;
                    self.pos += 3;
                    let needs_decode = has_cr || (!is_raw && has_backslash);
                    return Ok(Token {
                        kind: TokenKind::String(StringPiece {
                            is_bytes,
                            is_raw,
                            is_triple: true,
                            token_offset,
                            content_start,
                            content_end,
                            needs_decode,
                        }),
                        offset: token_offset,
                    });
                } else if b == b'\\' {
                    has_backslash = true;
                    self.pos += 1;
                    if self.pos >= self.bytes.len() {
                        return Err(ParseError::Syntax {
                            offset: token_offset,
                            message: Cow::Borrowed("unterminated triple-quoted string literal"),
                        });
                    }
                    let next = self.bytes[self.pos];
                    if next == b'\r' {
                        has_cr = true;
                        self.pos += 1;
                        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'\n' {
                            self.pos += 1;
                        }
                    } else if next >= 0x80 {
                        if is_bytes {
                            return Err(ParseError::Syntax {
                                offset: self.pos,
                                message: Cow::Borrowed(
                                    "bytes can only contain ASCII literal characters",
                                ),
                            });
                        }
                        let ch_len = self.input[self.pos..].chars().next().unwrap().len_utf8();
                        self.pos += ch_len;
                    } else {
                        self.pos += 1;
                    }
                } else {
                    if b == b'\r' {
                        has_cr = true;
                    } else if is_bytes && b >= 0x80 {
                        return Err(ParseError::Syntax {
                            offset: self.pos,
                            message: Cow::Borrowed(
                                "bytes can only contain ASCII literal characters",
                            ),
                        });
                    }
                    self.pos += 1;
                }
            }
        } else {
            loop {
                if self.pos >= self.bytes.len() {
                    return Err(ParseError::Syntax {
                        offset: token_offset,
                        message: Cow::Borrowed("unterminated string literal"),
                    });
                }
                let b = self.bytes[self.pos];
                if b == quote {
                    let content_end = self.pos;
                    self.pos += 1;
                    let needs_decode = has_cr || (!is_raw && has_backslash);
                    return Ok(Token {
                        kind: TokenKind::String(StringPiece {
                            is_bytes,
                            is_raw,
                            is_triple: false,
                            token_offset,
                            content_start,
                            content_end,
                            needs_decode,
                        }),
                        offset: token_offset,
                    });
                } else if b == b'\n' || b == b'\r' {
                    return Err(ParseError::Syntax {
                        offset: token_offset,
                        message: Cow::Borrowed("unterminated string literal"),
                    });
                } else if b == b'\\' {
                    has_backslash = true;
                    self.pos += 1;
                    if self.pos >= self.bytes.len() {
                        return Err(ParseError::Syntax {
                            offset: token_offset,
                            message: Cow::Borrowed("unterminated string literal"),
                        });
                    }
                    let next = self.bytes[self.pos];
                    if next == b'\r' {
                        has_cr = true;
                        self.pos += 1;
                        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'\n' {
                            self.pos += 1;
                        }
                    } else if next >= 0x80 {
                        if is_bytes {
                            return Err(ParseError::Syntax {
                                offset: self.pos,
                                message: Cow::Borrowed(
                                    "bytes can only contain ASCII literal characters",
                                ),
                            });
                        }
                        let ch_len = self.input[self.pos..].chars().next().unwrap().len_utf8();
                        self.pos += ch_len;
                    } else {
                        self.pos += 1;
                    }
                } else {
                    if is_bytes && b >= 0x80 {
                        return Err(ParseError::Syntax {
                            offset: self.pos,
                            message: Cow::Borrowed(
                                "bytes can only contain ASCII literal characters",
                            ),
                        });
                    }
                    self.pos += 1;
                }
            }
        }
    }

    fn scan_number<E>(
        &mut self,
        start: usize,
        starts_with_dot: bool,
    ) -> Result<Token<'a>, ParseError<E>> {
        let mut i = start;
        let mut is_float = starts_with_dot;
        let mut is_imag = false;

        if !starts_with_dot
            && self.bytes[i] == b'0'
            && i + 1 < self.bytes.len()
            && matches!(self.bytes[i + 1], b'x' | b'X' | b'o' | b'O' | b'b' | b'B')
        {
            let prefix = self.bytes[i + 1] | 0x20;
            i += 2;
            while i < self.bytes.len() {
                let b = self.bytes[i];
                let ok = match prefix {
                    b'x' => b.is_ascii_hexdigit() || b == b'_',
                    b'o' => (b'0'..=b'7').contains(&b) || b == b'_',
                    b'b' => b == b'0' || b == b'1' || b == b'_',
                    _ => false,
                };
                if ok {
                    i += 1;
                } else {
                    break;
                }
            }
            if i < self.bytes.len() {
                let b = self.bytes[i];
                if b.is_ascii_digit() {
                    let msg = match prefix {
                        b'b' => "invalid binary literal",
                        b'o' => "invalid octal literal",
                        _ => "invalid hexadecimal literal",
                    };
                    return Err(ParseError::Syntax {
                        offset: start,
                        message: Cow::Borrowed(msg),
                    });
                }
                if b.is_ascii_alphabetic() || b == b'_' || b >= 0x80 {
                    return self.check_number_trailing_ident(start, i, false);
                }
            }
            self.pos = i;
            return Ok(Token {
                kind: TokenKind::Int(&self.input[start..i]),
                offset: start,
            });
        }

        if !starts_with_dot {
            while i < self.bytes.len() && (self.bytes[i].is_ascii_digit() || self.bytes[i] == b'_')
            {
                i += 1;
            }
        }

        // Fractional dot: only consume if `!starts_with_dot` and followed by non-`.` (avoid eating `1...`)
        if starts_with_dot || (i < self.bytes.len() && self.bytes[i] == b'.') {
            // Note: `1...` in Python is SyntaxError, handled if `..` follows.
            is_float = true;
            i += 1;
            while i < self.bytes.len() && (self.bytes[i].is_ascii_digit() || self.bytes[i] == b'_')
            {
                i += 1;
            }
        }

        // Exponent
        if i < self.bytes.len() && (self.bytes[i] == b'e' || self.bytes[i] == b'E') {
            is_float = true;
            i += 1;
            if i < self.bytes.len() && (self.bytes[i] == b'+' || self.bytes[i] == b'-') {
                i += 1;
            }
            while i < self.bytes.len() && (self.bytes[i].is_ascii_digit() || self.bytes[i] == b'_')
            {
                i += 1;
            }
        }

        // Imaginary suffix
        if i < self.bytes.len() && (self.bytes[i] == b'j' || self.bytes[i] == b'J') {
            is_imag = true;
            i += 1;
            // Disallow `_j`
            if i >= 2 && self.bytes[i - 2] == b'_' {
                return Err(ParseError::Syntax {
                    offset: start,
                    message: Cow::Borrowed("invalid imaginary literal"),
                });
            }
        }

        // Reject invalid trailing identifier characters directly attached to number
        // (while letting `1and 2` etc. fall back to CPython for exact SyntaxWarning behavior).
        if i < self.bytes.len() {
            let b = self.bytes[i];
            if is_imag && b.is_ascii_digit() {
                return Err(ParseError::Syntax {
                    offset: start,
                    message: Cow::Borrowed("invalid imaginary literal"),
                });
            }
            if b.is_ascii_alphabetic() || b == b'_' || b >= 0x80 {
                return self.check_number_trailing_ident(start, i, is_imag);
            }
        }

        self.pos = i;
        let raw = &self.input[start..i];
        let kind = if is_imag {
            TokenKind::Imag(raw)
        } else if is_float {
            TokenKind::Float(raw)
        } else {
            TokenKind::Int(raw)
        };
        Ok(Token {
            kind,
            offset: start,
        })
    }

    fn check_number_trailing_ident<E>(
        &self,
        num_start: usize,
        ident_start: usize,
        is_imag: bool,
    ) -> Result<Token<'a>, ParseError<E>> {
        if self.bytes[ident_start] >= 0x80 {
            return Err(ParseError::NeedsFallback);
        }
        let mut end = ident_start;
        while end < self.bytes.len()
            && (self.bytes[end].is_ascii_alphanumeric() || self.bytes[end] == b'_')
        {
            end += 1;
        }
        let word = &self.input[ident_start..end];
        if matches!(
            word,
            "and"
                | "or"
                | "in"
                | "is"
                | "not"
                | "if"
                | "else"
                | "for"
                | "as"
                | "while"
                | "lambda"
                | "yield"
        ) {
            return Err(ParseError::NeedsFallback);
        }
        Err(ParseError::Syntax {
            offset: num_start,
            message: Cow::Borrowed(if is_imag {
                "invalid imaginary literal"
            } else {
                "invalid decimal literal"
            }),
        })
    }
}
