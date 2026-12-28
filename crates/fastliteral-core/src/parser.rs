use std::borrow::Cow;

use crate::builder::{Builder, WarningKind};
use crate::error::ParseError;
use crate::lexer::{Lexer, Token, TokenKind};
use crate::number::{parse_number, NumericKind};
use crate::string::{decode_pieces, StringPiece};

#[derive(Debug, Clone, Copy, PartialEq)]
enum ExprKind {
    UnsignedInt { f64_hint: Option<f64> },
    UnsignedFloat(f64),
    UnsignedComplex(f64),
    SignedInt { f64_hint: Option<f64> },
    SignedFloat(f64),
    BareSetName,
    Other,
}

impl ExprKind {
    #[inline]
    fn is_real_num(self) -> Option<Option<f64>> {
        match self {
            Self::UnsignedInt { f64_hint } | Self::SignedInt { f64_hint } => Some(f64_hint),
            Self::UnsignedFloat(f) | Self::SignedFloat(f) => Some(Some(f)),
            _ => None,
        }
    }
}

struct ParsedExpr<V> {
    /// `None` for a bare `set` name and for anything parsed after a deferred error.
    value: Option<V>,
    kind: ExprKind,
}

impl<V> ParsedExpr<V> {
    #[inline]
    fn other(value: Option<V>) -> Self {
        Self {
            value,
            kind: ExprKind::Other,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum PendingUnary {
    None,
    Plus(usize),
    Minus(usize),
    InvalidChain(usize),
}

struct PendingBinOp<V> {
    lhs: ParsedExpr<V>,
    op_offset: usize,
    subtract: bool,
}

struct ExprCtx<V> {
    unary: PendingUnary,
    binop: Option<PendingBinOp<V>>,
}

impl<V> Default for ExprCtx<V> {
    #[inline]
    fn default() -> Self {
        Self {
            unary: PendingUnary::None,
            binop: None,
        }
    }
}

enum Frame<B: Builder> {
    Paren {
        ctx: ExprCtx<B::Value>,
        items: Option<Vec<B::Value>>,
    },
    List {
        ctx: ExprCtx<B::Value>,
        items: Vec<B::Value>,
    },
    BraceFirst {
        ctx: ExprCtx<B::Value>,
    },
    DictKey {
        ctx: ExprCtx<B::Value>,
        dict: Option<B::DictBuilder>,
    },
    DictValue {
        ctx: ExprCtx<B::Value>,
        dict: Option<B::DictBuilder>,
        key: Option<B::Value>,
    },
    Set {
        ctx: ExprCtx<B::Value>,
        set: Option<B::SetBuilder>,
    },
}

enum DeferredError<E> {
    None,
    Malformed(usize),
    Builder(E),
}

/// Zero-allocation builder wrapper used during two-phase syntax checking after a
/// deferred `ValueError`/`TypeError`. Preserves digit-limit checks, `\N{...}`
/// lookups, and escape warnings while discarding constructed values.
struct DiscardBuilder<'a, B>(&'a mut B);

impl<B: Builder> Builder for DiscardBuilder<'_, B> {
    type Value = ();
    type Error = B::Error;
    type SetBuilder = ();
    type DictBuilder = ();

    fn none(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn bool(&mut self, _v: bool) -> Result<(), Self::Error> {
        Ok(())
    }
    fn ellipsis(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn int_i64(&mut self, _v: i64) -> Result<(), Self::Error> {
        Ok(())
    }
    fn int_u64(&mut self, _v: u64) -> Result<(), Self::Error> {
        Ok(())
    }
    fn int_big(
        &mut self,
        _digits: &str,
        _radix: u32,
        _negative: bool,
        _has_underscores: bool,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    fn neg_int(&mut self, _v: ()) -> Result<(), Self::Error> {
        Ok(())
    }
    fn float(&mut self, _v: f64) -> Result<(), Self::Error> {
        Ok(())
    }
    fn complex(&mut self, _real: f64, _imag: f64) -> Result<(), Self::Error> {
        Ok(())
    }
    fn combine_complex(
        &mut self,
        _real_val: &(),
        _real_f64_hint: Option<f64>,
        _imag: f64,
        _subtract: bool,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    fn str(&mut self, _s: &str) -> Result<(), Self::Error> {
        Ok(())
    }
    fn str_codepoints(&mut self, _codepoints: &[u32]) -> Result<(), Self::Error> {
        Ok(())
    }
    fn bytes(&mut self, _b: &[u8]) -> Result<(), Self::Error> {
        Ok(())
    }
    fn list(&mut self, _items: Vec<()>) -> Result<(), Self::Error> {
        Ok(())
    }
    fn tuple(&mut self, _items: Vec<()>) -> Result<(), Self::Error> {
        Ok(())
    }
    fn empty_set(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn begin_set(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn set_add(&mut self, _set: &mut (), _item: ()) -> Result<(), Self::Error> {
        Ok(())
    }
    fn finish_set(&mut self, _set: ()) -> Result<(), Self::Error> {
        Ok(())
    }
    fn begin_dict(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn dict_set_item(&mut self, _dict: &mut (), _key: (), _val: ()) -> Result<(), Self::Error> {
        Ok(())
    }
    fn finish_dict(&mut self, _dict: ()) -> Result<(), Self::Error> {
        Ok(())
    }
    fn int_max_str_digits(&mut self) -> Result<usize, Self::Error> {
        self.0.int_max_str_digits()
    }
    fn lookup_unicode_name(&mut self, name: &str) -> Result<Option<char>, Self::Error> {
        self.0.lookup_unicode_name(name)
    }
    fn warn(&mut self, kind: WarningKind, offset: usize) {
        self.0.warn(kind, offset);
    }
}

/// Iterative state-machine parser (zero C-stack recursion) parameterized over `<B: Builder>`.
pub(crate) struct Parser<'a, B: Builder> {
    input: &'a str,
    lexer: Lexer<'a>,
    cur: Token<'a>,
    builder: &'a mut B,
    deferred: DeferredError<B::Error>,
}

impl<'a, B: Builder> Parser<'a, B> {
    pub(crate) fn new(input: &'a str, builder: &'a mut B) -> Result<Self, ParseError<B::Error>> {
        let mut lexer = Lexer::new(input)?;
        let cur = lexer.next_token()?;
        Ok(Self {
            input,
            lexer,
            cur,
            builder,
            deferred: DeferredError::None,
        })
    }

    #[inline]
    fn discarding(&self) -> bool {
        !matches!(self.deferred, DeferredError::None)
    }

    #[inline]
    fn record_malformed(&mut self, offset: usize) {
        if matches!(self.deferred, DeferredError::None) {
            self.deferred = DeferredError::Malformed(offset);
        }
    }

    #[inline]
    fn record_builder(&mut self, err: B::Error) {
        if matches!(self.deferred, DeferredError::None) {
            self.deferred = DeferredError::Builder(err);
        }
    }

    /// Runs a builder step, deferring its error. Does nothing once an error is deferred.
    #[inline]
    fn build<T>(&mut self, step: impl FnOnce(&mut B) -> Result<T, B::Error>) -> Option<T> {
        if self.discarding() {
            return None;
        }
        match step(self.builder) {
            Ok(v) => Some(v),
            Err(e) => {
                self.record_builder(e);
                None
            }
        }
    }

    /// Defers a builder error from literal decoding, passing other errors through.
    #[inline]
    fn defer_builder_error<T>(
        &mut self,
        res: Result<T, ParseError<B::Error>>,
    ) -> Result<Option<T>, ParseError<B::Error>> {
        match res {
            Ok(v) => Ok(Some(v)),
            Err(ParseError::Builder(e)) => {
                self.record_builder(e);
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    #[inline]
    fn advance(&mut self) -> Result<Token<'a>, ParseError<B::Error>> {
        let prev = self.cur;
        self.cur = self.lexer.next_token()?;
        Ok(prev)
    }

    #[inline]
    fn syntax_err<T>(&self, offset: usize, msg: &'static str) -> Result<T, ParseError<B::Error>> {
        Err(ParseError::Syntax {
            offset,
            message: Cow::Borrowed(msg),
        })
    }

    pub(crate) fn parse_eval(mut self) -> Result<B::Value, ParseError<B::Error>> {
        while self.cur.kind == TokenKind::Newline {
            self.advance()?;
        }
        if self.cur.kind == TokenKind::Eof {
            return self.syntax_err(self.cur.offset, "invalid syntax");
        }

        let mut stack: Vec<Frame<B>> = Vec::new();
        let mut ctx = ExprCtx::default();
        let mut top_tuple: Option<Vec<B::Value>> = None;

        let final_val = 'parse_operand: loop {
            ctx.unary = self.scan_unary_chain()?;

            let mut operand = match self.cur.kind {
                TokenKind::LParen => {
                    self.advance()?;
                    match self.cur.kind {
                        TokenKind::RParen => {
                            self.advance()?;
                            ParsedExpr::other(self.build(|b| b.tuple(Vec::new())))
                        }
                        TokenKind::Star => return Err(ParseError::NeedsFallback),
                        _ => {
                            stack.push(Frame::Paren {
                                ctx: std::mem::take(&mut ctx),
                                items: None,
                            });
                            continue 'parse_operand;
                        }
                    }
                }
                TokenKind::LBracket => {
                    self.advance()?;
                    match self.cur.kind {
                        TokenKind::RBracket => {
                            self.advance()?;
                            ParsedExpr::other(self.build(|b| b.list(Vec::new())))
                        }
                        TokenKind::Star => return Err(ParseError::NeedsFallback),
                        _ => {
                            stack.push(Frame::List {
                                ctx: std::mem::take(&mut ctx),
                                items: Vec::with_capacity(8),
                            });
                            continue 'parse_operand;
                        }
                    }
                }
                TokenKind::LBrace => {
                    self.advance()?;
                    match self.cur.kind {
                        TokenKind::RBrace => {
                            self.advance()?;
                            ParsedExpr::other(self.build(|b| {
                                let dict = b.begin_dict()?;
                                b.finish_dict(dict)
                            }))
                        }
                        TokenKind::Star | TokenKind::DoubleStar => {
                            return Err(ParseError::NeedsFallback);
                        }
                        _ => {
                            stack.push(Frame::BraceFirst {
                                ctx: std::mem::take(&mut ctx),
                            });
                            continue 'parse_operand;
                        }
                    }
                }
                TokenKind::Int(raw)
                    if matches!(ctx.unary, PendingUnary::Minus(_)) && !self.discarding() =>
                {
                    let tok = self.advance()?;
                    ctx.unary = PendingUnary::None;
                    self.build_number(raw, tok.offset, true)?
                }
                _ => self.parse_atomic_primary()?,
            };

            // Each iteration completes one operand; closing a container makes that container
            // the next operand of the enclosing expression.
            loop {
                operand = self.apply_postfix_check(operand)?;

                // Allow `(set)` / `((set))` to bubble `BareSetName` out through parens
                // only when there is no unary/binary operator wrapping it inside those parens.
                let preserve_bare_set = operand.kind == ExprKind::BareSetName
                    && matches!(ctx.unary, PendingUnary::None)
                    && ctx.binop.is_none()
                    && self.cur.kind == TokenKind::RParen
                    && matches!(stack.last(), Some(Frame::Paren { items: None, .. }));

                if operand.kind == ExprKind::BareSetName && !preserve_bare_set {
                    self.check_trailing_expr_operator()?;
                    self.record_malformed(self.cur.offset);
                    operand = ParsedExpr::other(None);
                }

                operand = self.apply_unary(ctx.unary, operand);
                ctx.unary = PendingUnary::None;

                if let Some(pending) = ctx.binop.take() {
                    operand = self.apply_binop(pending, operand);
                }

                if matches!(self.cur.kind, TokenKind::Plus | TokenKind::Minus) {
                    let op_tok = self.advance()?;
                    ctx.binop = Some(PendingBinOp {
                        lhs: operand,
                        op_offset: op_tok.offset,
                        subtract: op_tok.kind == TokenKind::Minus,
                    });
                    continue 'parse_operand;
                }

                self.check_trailing_expr_operator()?;

                // `ctx` is empty again here, so arms that expect another operand can push
                // their frame and continue without resetting it.
                let (outer_ctx, value) = match stack.pop() {
                    Some(Frame::Paren {
                        ctx: outer_ctx,
                        items,
                    }) => {
                        self.reject_comprehension()?;
                        if items.is_none() && self.cur.kind != TokenKind::Comma {
                            // Plain grouping: keep the operand's kind.
                            if self.cur.kind != TokenKind::RParen {
                                return self.syntax_err(self.cur.offset, "invalid syntax");
                            }
                            self.advance()?;
                            ctx = outer_ctx;
                            continue;
                        }
                        let mut items = items.unwrap_or_else(|| Vec::with_capacity(4));
                        self.push_item(&mut items, operand.value);
                        if !self.end_item(TokenKind::RParen, TokenKind::Star)? {
                            stack.push(Frame::Paren {
                                ctx: outer_ctx,
                                items: Some(items),
                            });
                            continue 'parse_operand;
                        }
                        (outer_ctx, self.build(|b| b.tuple(items)))
                    }

                    Some(Frame::List {
                        ctx: outer_ctx,
                        mut items,
                    }) => {
                        self.reject_comprehension()?;
                        self.push_item(&mut items, operand.value);
                        if !self.end_item(TokenKind::RBracket, TokenKind::Star)? {
                            stack.push(Frame::List {
                                ctx: outer_ctx,
                                items,
                            });
                            continue 'parse_operand;
                        }
                        (outer_ctx, self.build(|b| b.list(items)))
                    }

                    Some(Frame::BraceFirst { ctx: outer_ctx }) => {
                        self.reject_comprehension()?;
                        if self.cur.kind == TokenKind::Colon {
                            self.advance()?;
                            let dict = self.build(|b| b.begin_dict());
                            stack.push(Frame::DictValue {
                                ctx: outer_ctx,
                                dict,
                                key: operand.value,
                            });
                            continue 'parse_operand;
                        }
                        let set = operand.value.and_then(|item| {
                            self.build(|b| {
                                let mut set = b.begin_set()?;
                                b.set_add(&mut set, item)?;
                                Ok(set)
                            })
                        });
                        if !self.end_item(TokenKind::RBrace, TokenKind::Star)? {
                            stack.push(Frame::Set {
                                ctx: outer_ctx,
                                set,
                            });
                            continue 'parse_operand;
                        }
                        (
                            outer_ctx,
                            set.and_then(|set| self.build(|b| b.finish_set(set))),
                        )
                    }

                    Some(Frame::Set {
                        ctx: outer_ctx,
                        set,
                    }) => {
                        self.reject_comprehension()?;
                        let set = set.zip(operand.value).and_then(|(mut set, item)| {
                            self.build(|b| {
                                b.set_add(&mut set, item)?;
                                Ok(set)
                            })
                        });
                        if !self.end_item(TokenKind::RBrace, TokenKind::Star)? {
                            stack.push(Frame::Set {
                                ctx: outer_ctx,
                                set,
                            });
                            continue 'parse_operand;
                        }
                        (
                            outer_ctx,
                            set.and_then(|set| self.build(|b| b.finish_set(set))),
                        )
                    }

                    Some(Frame::DictKey {
                        ctx: outer_ctx,
                        dict,
                    }) => {
                        if self.cur.kind != TokenKind::Colon {
                            return self
                                .syntax_err(self.cur.offset, "':' expected after dictionary key");
                        }
                        self.advance()?;
                        stack.push(Frame::DictValue {
                            ctx: outer_ctx,
                            dict,
                            key: operand.value,
                        });
                        continue 'parse_operand;
                    }

                    Some(Frame::DictValue {
                        ctx: outer_ctx,
                        dict,
                        key,
                    }) => {
                        self.reject_comprehension()?;
                        let dict = match (dict, key, operand.value) {
                            (Some(mut dict), Some(key), Some(val)) => self.build(|b| {
                                b.dict_set_item(&mut dict, key, val)?;
                                Ok(dict)
                            }),
                            _ => None,
                        };
                        if !self.end_item(TokenKind::RBrace, TokenKind::DoubleStar)? {
                            stack.push(Frame::DictKey {
                                ctx: outer_ctx,
                                dict,
                            });
                            continue 'parse_operand;
                        }
                        (
                            outer_ctx,
                            dict.and_then(|dict| self.build(|b| b.finish_dict(dict))),
                        )
                    }

                    None => {
                        let has_comma = self.cur.kind == TokenKind::Comma;
                        if !has_comma && top_tuple.is_none() {
                            break 'parse_operand operand.value;
                        }
                        let mut items = top_tuple.take().unwrap_or_else(|| Vec::with_capacity(4));
                        self.push_item(&mut items, operand.value);
                        if has_comma {
                            self.advance()?;
                            match self.cur.kind {
                                TokenKind::Newline | TokenKind::Eof => {}
                                TokenKind::Star => return Err(ParseError::NeedsFallback),
                                _ => {
                                    top_tuple = Some(items);
                                    continue 'parse_operand;
                                }
                            }
                        }
                        break 'parse_operand self.build(|b| b.tuple(items));
                    }
                };

                ctx = outer_ctx;
                operand = ParsedExpr::other(value);
            }
        };

        while self.cur.kind == TokenKind::Newline {
            self.advance()?;
        }

        if self.cur.kind != TokenKind::Eof {
            self.check_trailing_expr_operator()?;
            return self.syntax_err(self.cur.offset, "invalid syntax");
        }

        match self.deferred {
            DeferredError::None => Ok(final_val.expect("valid parse must produce a value")),
            DeferredError::Malformed(offset) => Err(ParseError::Malformed { offset }),
            DeferredError::Builder(err) => Err(ParseError::Builder(err)),
        }
    }

    #[inline]
    fn reject_comprehension(&self) -> Result<(), ParseError<B::Error>> {
        if matches!(self.cur.kind, TokenKind::Ident("for" | "async")) {
            return Err(ParseError::NeedsFallback);
        }
        Ok(())
    }

    /// Appends a container item, or frees the collected ones once an error is deferred.
    #[inline]
    fn push_item(&self, items: &mut Vec<B::Value>, value: Option<B::Value>) {
        if self.discarding() {
            items.clear();
        } else {
            items.extend(value);
        }
    }

    /// Consumes the separator after a container item: a comma, the `close` token, or both.
    /// Returns `true` if the container ended. `unpack` is the unpacking operator that may
    /// start the next item.
    #[inline]
    fn end_item(
        &mut self,
        close: TokenKind<'a>,
        unpack: TokenKind<'a>,
    ) -> Result<bool, ParseError<B::Error>> {
        if self.cur.kind == TokenKind::Comma {
            self.advance()?;
            if self.cur.kind == unpack {
                return Err(ParseError::NeedsFallback);
            }
            if self.cur.kind != close {
                return Ok(false);
            }
        } else if self.cur.kind != close {
            return self.syntax_err(self.cur.offset, "invalid syntax");
        }
        self.advance()?;
        Ok(true)
    }

    fn scan_unary_chain(&mut self) -> Result<PendingUnary, ParseError<B::Error>> {
        let mut count = 0usize;
        let mut first_offset = 0usize;
        let mut first_minus = false;

        while matches!(self.cur.kind, TokenKind::Plus | TokenKind::Minus) {
            let tok = self.advance()?;
            if count == 0 {
                first_offset = tok.offset;
                first_minus = tok.kind == TokenKind::Minus;
            }
            count += 1;
        }

        Ok(match count {
            0 => PendingUnary::None,
            1 if first_minus => PendingUnary::Minus(first_offset),
            1 => PendingUnary::Plus(first_offset),
            _ => PendingUnary::InvalidChain(first_offset),
        })
    }

    fn apply_unary(
        &mut self,
        unary: PendingUnary,
        expr: ParsedExpr<B::Value>,
    ) -> ParsedExpr<B::Value> {
        let (is_minus, op_offset) = match unary {
            PendingUnary::None => return expr,
            PendingUnary::Plus(off) => (false, off),
            PendingUnary::Minus(off) => (true, off),
            PendingUnary::InvalidChain(off) => {
                self.record_malformed(off);
                return ParsedExpr::other(None);
            }
        };

        if self.discarding() {
            return ParsedExpr::other(None);
        }

        match expr.kind {
            ExprKind::UnsignedInt { f64_hint } if is_minus => ParsedExpr {
                value: expr.value.and_then(|v| self.build(|b| b.neg_int(v))),
                kind: ExprKind::SignedInt {
                    f64_hint: f64_hint.map(|x| -x),
                },
            },
            ExprKind::UnsignedInt { f64_hint } => ParsedExpr {
                value: expr.value,
                kind: ExprKind::SignedInt { f64_hint },
            },
            ExprKind::UnsignedFloat(f) if is_minus => ParsedExpr {
                value: self.build(|b| b.float(-f)),
                kind: ExprKind::SignedFloat(-f),
            },
            ExprKind::UnsignedFloat(f) => ParsedExpr {
                value: expr.value,
                kind: ExprKind::SignedFloat(f),
            },
            ExprKind::UnsignedComplex(imag) if is_minus => {
                ParsedExpr::other(self.build(|b| b.complex(-0.0, -imag)))
            }
            ExprKind::UnsignedComplex(_) => ParsedExpr::other(expr.value),
            _ => {
                self.record_malformed(op_offset);
                ParsedExpr::other(None)
            }
        }
    }

    fn apply_binop(
        &mut self,
        pending: PendingBinOp<B::Value>,
        rhs: ParsedExpr<B::Value>,
    ) -> ParsedExpr<B::Value> {
        if self.discarding() {
            return ParsedExpr::other(None);
        }

        if let (Some(real_f64_hint), Some(real_val), ExprKind::UnsignedComplex(imag)) =
            (pending.lhs.kind.is_real_num(), &pending.lhs.value, rhs.kind)
        {
            return ParsedExpr::other(
                self.build(|b| b.combine_complex(real_val, real_f64_hint, imag, pending.subtract)),
            );
        }
        self.record_malformed(pending.op_offset);
        ParsedExpr::other(None)
    }

    fn apply_postfix_check(
        &mut self,
        mut expr: ParsedExpr<B::Value>,
    ) -> Result<ParsedExpr<B::Value>, ParseError<B::Error>> {
        loop {
            match self.cur.kind {
                TokenKind::LParen if expr.kind == ExprKind::BareSetName => {
                    self.advance()?;
                    if self.cur.kind != TokenKind::RParen {
                        return Err(ParseError::NeedsFallback);
                    }
                    self.advance()?;
                    expr = ParsedExpr::other(self.build(|b| b.empty_set()));
                }
                TokenKind::LParen | TokenKind::LBracket => return Err(ParseError::NeedsFallback),
                TokenKind::Dot => {
                    self.advance()?;
                    match self.cur.kind {
                        TokenKind::Ident(_) | TokenKind::Set => {
                            return Err(ParseError::NeedsFallback);
                        }
                        _ => return self.syntax_err(self.cur.offset, "invalid syntax"),
                    }
                }
                _ => return Ok(expr),
            }
        }
    }

    #[inline]
    fn check_trailing_expr_operator(&self) -> Result<(), ParseError<B::Error>> {
        match self.cur.kind {
            TokenKind::ExprOp | TokenKind::Star | TokenKind::DoubleStar => {
                Err(ParseError::NeedsFallback)
            }
            TokenKind::Ident(kw) if is_expr_keyword(kw) => Err(ParseError::NeedsFallback),
            _ => Ok(()),
        }
    }

    fn build_number(
        &mut self,
        raw: &str,
        offset: usize,
        negative_int: bool,
    ) -> Result<ParsedExpr<B::Value>, ParseError<B::Error>> {
        if self.discarding() {
            let res = parse_number(raw, offset, negative_int, &mut DiscardBuilder(self.builder));
            self.defer_builder_error(res)?;
            return Ok(ParsedExpr::other(None));
        }
        let res = parse_number(raw, offset, negative_int, self.builder);
        let Some((val, nkind)) = self.defer_builder_error(res)? else {
            return Ok(ParsedExpr::other(None));
        };
        Ok(ParsedExpr {
            value: Some(val),
            kind: match nkind {
                NumericKind::Int { f64_hint } if negative_int => ExprKind::SignedInt { f64_hint },
                NumericKind::Int { f64_hint } => ExprKind::UnsignedInt { f64_hint },
                NumericKind::Float(f) => ExprKind::UnsignedFloat(f),
                NumericKind::Imag(im) => ExprKind::UnsignedComplex(im),
            },
        })
    }

    fn parse_atomic_primary(&mut self) -> Result<ParsedExpr<B::Value>, ParseError<B::Error>> {
        let tok = self.cur;
        match tok.kind {
            TokenKind::Int(raw) | TokenKind::Float(raw) | TokenKind::Imag(raw) => {
                self.advance()?;
                self.build_number(raw, tok.offset, false)
            }
            TokenKind::True => {
                self.advance()?;
                Ok(ParsedExpr::other(self.build(|b| b.bool(true))))
            }
            TokenKind::False => {
                self.advance()?;
                Ok(ParsedExpr::other(self.build(|b| b.bool(false))))
            }
            TokenKind::None => {
                self.advance()?;
                Ok(ParsedExpr::other(self.build(|b| b.none())))
            }
            TokenKind::Ellipsis => {
                self.advance()?;
                Ok(ParsedExpr::other(self.build(|b| b.ellipsis())))
            }
            TokenKind::String(first_piece) => self.parse_string_sequence(first_piece),
            TokenKind::Set => {
                self.advance()?;
                Ok(ParsedExpr {
                    value: None,
                    kind: ExprKind::BareSetName,
                })
            }
            TokenKind::FString => Err(ParseError::NeedsFallback),
            TokenKind::ExprOp if self.input.as_bytes().get(tok.offset) == Some(&b'~') => {
                Err(ParseError::NeedsFallback)
            }
            TokenKind::Star | TokenKind::DoubleStar => Err(ParseError::NeedsFallback),
            TokenKind::Ident(ident) => {
                if is_expr_only_prefix_keyword(ident) {
                    return Err(ParseError::NeedsFallback);
                }
                if is_stmt_keyword(ident) {
                    return self.syntax_err(tok.offset, "invalid syntax");
                }
                self.advance()?;
                if matches!(
                    self.cur.kind,
                    TokenKind::LParen | TokenKind::LBracket | TokenKind::Dot
                ) {
                    return Err(ParseError::NeedsFallback);
                }
                self.check_trailing_expr_operator()?;
                self.record_malformed(tok.offset);
                Ok(ParsedExpr::other(None))
            }
            _ => self.syntax_err(tok.offset, "invalid syntax"),
        }
    }

    fn parse_string_sequence(
        &mut self,
        first_piece: StringPiece,
    ) -> Result<ParsedExpr<B::Value>, ParseError<B::Error>> {
        self.advance()?;

        // Only a dict key can be followed by a colon.
        if self.cur.kind == TokenKind::Colon && !first_piece.is_bytes && !first_piece.needs_decode {
            let key = &self.input[first_piece.content_start..first_piece.content_end];
            return Ok(ParsedExpr::other(self.build(|b| b.key_str(key))));
        }

        // Avoid the `Vec` for the common case of a single literal.
        if !matches!(self.cur.kind, TokenKind::String(_) | TokenKind::FString) {
            return self.build_string(&[first_piece]);
        }

        let mut pieces = Vec::with_capacity(4);
        pieces.push(first_piece);

        while let TokenKind::String(piece) = self.cur.kind {
            if piece.is_bytes != first_piece.is_bytes {
                return self
                    .syntax_err(piece.token_offset, "cannot mix bytes and nonbytes literals");
            }
            pieces.push(piece);
            self.advance()?;
        }

        if self.cur.kind == TokenKind::FString {
            return Err(ParseError::NeedsFallback);
        }

        self.build_string(&pieces)
    }

    fn build_string(
        &mut self,
        pieces: &[StringPiece],
    ) -> Result<ParsedExpr<B::Value>, ParseError<B::Error>> {
        if self.discarding() {
            let res = decode_pieces(self.input, pieces, &mut DiscardBuilder(self.builder));
            self.defer_builder_error(res)?;
            return Ok(ParsedExpr::other(None));
        }
        let res = decode_pieces(self.input, pieces, self.builder);
        Ok(ParsedExpr::other(self.defer_builder_error(res)?))
    }
}

#[inline]
fn is_expr_keyword(kw: &str) -> bool {
    matches!(
        kw,
        "and" | "or" | "in" | "is" | "not" | "if" | "else" | "for" | "async"
    )
}

#[inline]
fn is_expr_only_prefix_keyword(kw: &str) -> bool {
    matches!(kw, "lambda" | "not" | "await" | "yield")
}

#[inline]
fn is_stmt_keyword(kw: &str) -> bool {
    matches!(
        kw,
        "False"
            | "None"
            | "True"
            | "and"
            | "as"
            | "assert"
            | "async"
            | "break"
            | "class"
            | "continue"
            | "def"
            | "del"
            | "elif"
            | "else"
            | "except"
            | "finally"
            | "for"
            | "from"
            | "global"
            | "if"
            | "import"
            | "in"
            | "is"
            | "nonlocal"
            | "or"
            | "pass"
            | "raise"
            | "return"
            | "try"
            | "while"
            | "with"
    )
}
