use std::borrow::Cow;

use crate::builder::{Builder, WarningKind};
use crate::error::ParseError;
use crate::lexer::{Lexer, Token, TokenKind};
use crate::number::{parse_number, NumericKind};
use crate::string::{decode_bytes_pieces, decode_str_pieces, StringPiece};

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
    value: Option<V>,
    kind: ExprKind,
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
    fn warn(&mut self, kind: WarningKind, offset: usize) -> Result<(), Self::Error> {
        self.0.warn(kind, offset)
    }
    fn is_syntax_like_error(&self, err: &Self::Error) -> bool {
        self.0.is_syntax_like_error(err)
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
        let mut ctx = ExprCtx {
            unary: PendingUnary::None,
            binop: None,
        };
        let mut top_tuple: Option<Vec<B::Value>> = None;
        let final_val: Option<B::Value>;

        'parse_operand: loop {
            ctx.unary = self.scan_unary_chain()?;

            let mut operand = match self.cur.kind {
                TokenKind::LParen => {
                    self.advance()?;
                    if self.cur.kind == TokenKind::RParen {
                        self.advance()?;
                        let val = if !self.discarding() {
                            match self.builder.tuple(Vec::new()) {
                                Ok(v) => Some(v),
                                Err(e) => {
                                    self.record_builder(e);
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        ParsedExpr {
                            value: val,
                            kind: ExprKind::Other,
                        }
                    } else if self.cur.kind == TokenKind::Star {
                        return Err(ParseError::NeedsFallback);
                    } else {
                        let saved = std::mem::replace(
                            &mut ctx,
                            ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            },
                        );
                        stack.push(Frame::Paren {
                            ctx: saved,
                            items: None,
                        });
                        continue 'parse_operand;
                    }
                }
                TokenKind::LBracket => {
                    self.advance()?;
                    if self.cur.kind == TokenKind::RBracket {
                        self.advance()?;
                        let val = if !self.discarding() {
                            match self.builder.list(Vec::new()) {
                                Ok(v) => Some(v),
                                Err(e) => {
                                    self.record_builder(e);
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        ParsedExpr {
                            value: val,
                            kind: ExprKind::Other,
                        }
                    } else if self.cur.kind == TokenKind::Star {
                        return Err(ParseError::NeedsFallback);
                    } else {
                        let saved = std::mem::replace(
                            &mut ctx,
                            ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            },
                        );
                        stack.push(Frame::List {
                            ctx: saved,
                            items: Vec::with_capacity(8),
                        });
                        continue 'parse_operand;
                    }
                }
                TokenKind::LBrace => {
                    self.advance()?;
                    if self.cur.kind == TokenKind::RBrace {
                        self.advance()?;
                        let val = if !self.discarding() {
                            match self
                                .builder
                                .begin_dict()
                                .and_then(|d| self.builder.finish_dict(d))
                            {
                                Ok(v) => Some(v),
                                Err(e) => {
                                    self.record_builder(e);
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        ParsedExpr {
                            value: val,
                            kind: ExprKind::Other,
                        }
                    } else if matches!(self.cur.kind, TokenKind::Star | TokenKind::DoubleStar) {
                        return Err(ParseError::NeedsFallback);
                    } else {
                        let saved = std::mem::replace(
                            &mut ctx,
                            ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            },
                        );
                        stack.push(Frame::BraceFirst { ctx: saved });
                        continue 'parse_operand;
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

            'reduce: loop {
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
                    operand = ParsedExpr {
                        value: None,
                        kind: ExprKind::Other,
                    };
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

                match stack.pop() {
                    Some(Frame::Paren {
                        ctx: saved_ctx,
                        mut items,
                    }) => {
                        if matches!(self.cur.kind, TokenKind::Ident("for" | "async")) {
                            return Err(ParseError::NeedsFallback);
                        }
                        if self.cur.kind == TokenKind::Comma {
                            let vec = items.get_or_insert_with(|| Vec::with_capacity(4));
                            if !self.discarding() {
                                if let Some(v) = operand.value {
                                    vec.push(v);
                                }
                            } else {
                                vec.clear();
                            }
                            self.advance()?;
                            if self.cur.kind == TokenKind::RParen {
                                self.advance()?;
                                let val = if !self.discarding() {
                                    match self.builder.tuple(items.unwrap_or_default()) {
                                        Ok(v) => Some(v),
                                        Err(e) => {
                                            self.record_builder(e);
                                            None
                                        }
                                    }
                                } else {
                                    None
                                };
                                ctx = saved_ctx;
                                operand = ParsedExpr {
                                    value: val,
                                    kind: ExprKind::Other,
                                };
                                continue 'reduce;
                            }
                            if self.cur.kind == TokenKind::Star {
                                return Err(ParseError::NeedsFallback);
                            }
                            stack.push(Frame::Paren {
                                ctx: saved_ctx,
                                items,
                            });
                            ctx = ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            };
                            continue 'parse_operand;
                        }

                        if self.cur.kind != TokenKind::RParen {
                            return self.syntax_err(self.cur.offset, "invalid syntax");
                        }
                        self.advance()?;
                        ctx = saved_ctx;
                        operand = if let Some(mut vec) = items {
                            let val = if !self.discarding() {
                                if let Some(v) = operand.value {
                                    vec.push(v);
                                }
                                match self.builder.tuple(vec) {
                                    Ok(v) => Some(v),
                                    Err(e) => {
                                        self.record_builder(e);
                                        None
                                    }
                                }
                            } else {
                                None
                            };
                            ParsedExpr {
                                value: val,
                                kind: ExprKind::Other,
                            }
                        } else {
                            operand
                        };
                        continue 'reduce;
                    }

                    Some(Frame::List {
                        ctx: saved_ctx,
                        mut items,
                    }) => {
                        if matches!(self.cur.kind, TokenKind::Ident("for" | "async")) {
                            return Err(ParseError::NeedsFallback);
                        }
                        if !self.discarding() {
                            if let Some(v) = operand.value {
                                items.push(v);
                            }
                        } else {
                            items.clear();
                        }

                        if self.cur.kind == TokenKind::Comma {
                            self.advance()?;
                            if self.cur.kind == TokenKind::RBracket {
                                self.advance()?;
                                let val = if !self.discarding() {
                                    match self.builder.list(items) {
                                        Ok(v) => Some(v),
                                        Err(e) => {
                                            self.record_builder(e);
                                            None
                                        }
                                    }
                                } else {
                                    None
                                };
                                ctx = saved_ctx;
                                operand = ParsedExpr {
                                    value: val,
                                    kind: ExprKind::Other,
                                };
                                continue 'reduce;
                            }
                            if self.cur.kind == TokenKind::Star {
                                return Err(ParseError::NeedsFallback);
                            }
                            stack.push(Frame::List {
                                ctx: saved_ctx,
                                items,
                            });
                            ctx = ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            };
                            continue 'parse_operand;
                        }

                        if self.cur.kind != TokenKind::RBracket {
                            return self.syntax_err(self.cur.offset, "invalid syntax");
                        }
                        self.advance()?;
                        let val = if !self.discarding() {
                            match self.builder.list(items) {
                                Ok(v) => Some(v),
                                Err(e) => {
                                    self.record_builder(e);
                                    None
                                }
                            }
                        } else {
                            None
                        };
                        ctx = saved_ctx;
                        operand = ParsedExpr {
                            value: val,
                            kind: ExprKind::Other,
                        };
                        continue 'reduce;
                    }

                    Some(Frame::BraceFirst { ctx: saved_ctx }) => {
                        if matches!(self.cur.kind, TokenKind::Ident("for" | "async")) {
                            return Err(ParseError::NeedsFallback);
                        }
                        if self.cur.kind == TokenKind::Colon {
                            self.advance()?;
                            let dict = if !self.discarding() {
                                match self.builder.begin_dict() {
                                    Ok(d) => Some(d),
                                    Err(e) => {
                                        self.record_builder(e);
                                        None
                                    }
                                }
                            } else {
                                None
                            };
                            stack.push(Frame::DictValue {
                                ctx: saved_ctx,
                                dict,
                                key: operand.value,
                            });
                            ctx = ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            };
                            continue 'parse_operand;
                        }

                        let mut set = if !self.discarding() {
                            match self.builder.begin_set() {
                                Ok(mut s) => {
                                    if let Some(v) = operand.value {
                                        if let Err(e) = self.builder.set_add(&mut s, v) {
                                            self.record_builder(e);
                                            None
                                        } else {
                                            Some(s)
                                        }
                                    } else {
                                        None
                                    }
                                }
                                Err(e) => {
                                    self.record_builder(e);
                                    None
                                }
                            }
                        } else {
                            None
                        };

                        if self.cur.kind == TokenKind::Comma {
                            self.advance()?;
                            if self.cur.kind == TokenKind::RBrace {
                                self.advance()?;
                                let val = self.finish_set_opt(set.take());
                                ctx = saved_ctx;
                                operand = ParsedExpr {
                                    value: val,
                                    kind: ExprKind::Other,
                                };
                                continue 'reduce;
                            }
                            if self.cur.kind == TokenKind::Star {
                                return Err(ParseError::NeedsFallback);
                            }
                            stack.push(Frame::Set {
                                ctx: saved_ctx,
                                set,
                            });
                            ctx = ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            };
                            continue 'parse_operand;
                        }

                        if self.cur.kind != TokenKind::RBrace {
                            return self.syntax_err(self.cur.offset, "invalid syntax");
                        }
                        self.advance()?;
                        let val = self.finish_set_opt(set);
                        ctx = saved_ctx;
                        operand = ParsedExpr {
                            value: val,
                            kind: ExprKind::Other,
                        };
                        continue 'reduce;
                    }

                    Some(Frame::DictKey {
                        ctx: saved_ctx,
                        dict,
                    }) => {
                        if self.cur.kind != TokenKind::Colon {
                            return self
                                .syntax_err(self.cur.offset, "':' expected after dictionary key");
                        }
                        self.advance()?;
                        stack.push(Frame::DictValue {
                            ctx: saved_ctx,
                            dict,
                            key: operand.value,
                        });
                        ctx = ExprCtx {
                            unary: PendingUnary::None,
                            binop: None,
                        };
                        continue 'parse_operand;
                    }

                    Some(Frame::DictValue {
                        ctx: saved_ctx,
                        mut dict,
                        key,
                    }) => {
                        if matches!(self.cur.kind, TokenKind::Ident("for" | "async")) {
                            return Err(ParseError::NeedsFallback);
                        }
                        if let (Some(ref mut d), Some(k), Some(v)) = (&mut dict, key, operand.value)
                        {
                            if !self.discarding() {
                                if let Err(e) = self.builder.dict_set_item(d, k, v) {
                                    self.record_builder(e);
                                    dict = None;
                                }
                            } else {
                                dict = None;
                            }
                        }

                        if self.cur.kind == TokenKind::Comma {
                            self.advance()?;
                            if self.cur.kind == TokenKind::RBrace {
                                self.advance()?;
                                let val = self.finish_dict_opt(dict);
                                ctx = saved_ctx;
                                operand = ParsedExpr {
                                    value: val,
                                    kind: ExprKind::Other,
                                };
                                continue 'reduce;
                            }
                            if self.cur.kind == TokenKind::DoubleStar {
                                return Err(ParseError::NeedsFallback);
                            }
                            stack.push(Frame::DictKey {
                                ctx: saved_ctx,
                                dict,
                            });
                            ctx = ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            };
                            continue 'parse_operand;
                        }

                        if self.cur.kind != TokenKind::RBrace {
                            return self.syntax_err(self.cur.offset, "invalid syntax");
                        }
                        self.advance()?;
                        let val = self.finish_dict_opt(dict);
                        ctx = saved_ctx;
                        operand = ParsedExpr {
                            value: val,
                            kind: ExprKind::Other,
                        };
                        continue 'reduce;
                    }

                    Some(Frame::Set {
                        ctx: saved_ctx,
                        mut set,
                    }) => {
                        if self.cur.kind == TokenKind::Colon {
                            return self.syntax_err(self.cur.offset, "invalid syntax");
                        }
                        if matches!(self.cur.kind, TokenKind::Ident("for" | "async")) {
                            return Err(ParseError::NeedsFallback);
                        }
                        if let (Some(ref mut s), Some(v)) = (&mut set, operand.value) {
                            if !self.discarding() {
                                if let Err(e) = self.builder.set_add(s, v) {
                                    self.record_builder(e);
                                    set = None;
                                }
                            } else {
                                set = None;
                            }
                        }

                        if self.cur.kind == TokenKind::Comma {
                            self.advance()?;
                            if self.cur.kind == TokenKind::RBrace {
                                self.advance()?;
                                let val = self.finish_set_opt(set);
                                ctx = saved_ctx;
                                operand = ParsedExpr {
                                    value: val,
                                    kind: ExprKind::Other,
                                };
                                continue 'reduce;
                            }
                            if self.cur.kind == TokenKind::Star {
                                return Err(ParseError::NeedsFallback);
                            }
                            stack.push(Frame::Set {
                                ctx: saved_ctx,
                                set,
                            });
                            ctx = ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            };
                            continue 'parse_operand;
                        }

                        if self.cur.kind != TokenKind::RBrace {
                            return self.syntax_err(self.cur.offset, "invalid syntax");
                        }
                        self.advance()?;
                        let val = self.finish_set_opt(set);
                        ctx = saved_ctx;
                        operand = ParsedExpr {
                            value: val,
                            kind: ExprKind::Other,
                        };
                        continue 'reduce;
                    }

                    None => {
                        if self.cur.kind == TokenKind::Comma {
                            let vec = top_tuple.get_or_insert_with(|| Vec::with_capacity(4));
                            if !self.discarding() {
                                if let Some(v) = operand.value {
                                    vec.push(v);
                                }
                            } else {
                                vec.clear();
                            }
                            self.advance()?;
                            if matches!(self.cur.kind, TokenKind::Newline | TokenKind::Eof) {
                                final_val = if !self.discarding() {
                                    let items = top_tuple.take().unwrap_or_default();
                                    match self.builder.tuple(items) {
                                        Ok(v) => Some(v),
                                        Err(e) => {
                                            self.record_builder(e);
                                            None
                                        }
                                    }
                                } else {
                                    None
                                };
                                break 'parse_operand;
                            }
                            if self.cur.kind == TokenKind::Star {
                                return Err(ParseError::NeedsFallback);
                            }
                            ctx = ExprCtx {
                                unary: PendingUnary::None,
                                binop: None,
                            };
                            continue 'parse_operand;
                        }

                        final_val = if let Some(mut vec) = top_tuple.take() {
                            if !self.discarding() {
                                if let Some(v) = operand.value {
                                    vec.push(v);
                                }
                                match self.builder.tuple(vec) {
                                    Ok(v) => Some(v),
                                    Err(e) => {
                                        self.record_builder(e);
                                        None
                                    }
                                }
                            } else {
                                None
                            }
                        } else {
                            operand.value
                        };
                        break 'parse_operand;
                    }
                }
            }
        }

        while self.cur.kind == TokenKind::Newline {
            self.advance()?;
        }

        if self.cur.kind != TokenKind::Eof {
            return match self.cur.kind {
                TokenKind::Ident(kw) if is_expr_keyword(kw) => Err(ParseError::NeedsFallback),
                TokenKind::ExprOp | TokenKind::Star | TokenKind::DoubleStar => {
                    Err(ParseError::NeedsFallback)
                }
                _ => self.syntax_err(self.cur.offset, "invalid syntax"),
            };
        }

        match self.deferred {
            DeferredError::None => Ok(final_val.expect("valid parse must produce a value")),
            DeferredError::Malformed(offset) => Err(ParseError::Malformed { offset }),
            DeferredError::Builder(err) => Err(ParseError::Builder(err)),
        }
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
                return ParsedExpr {
                    value: None,
                    kind: ExprKind::Other,
                };
            }
        };

        if self.discarding() {
            return ParsedExpr {
                value: None,
                kind: ExprKind::Other,
            };
        }

        match expr.kind {
            ExprKind::UnsignedInt { f64_hint } => {
                if is_minus {
                    let v = expr.value.expect("unsigned int has value");
                    match self.builder.neg_int(v) {
                        Ok(neg_v) => ParsedExpr {
                            value: Some(neg_v),
                            kind: ExprKind::SignedInt {
                                f64_hint: f64_hint.map(|x| -x),
                            },
                        },
                        Err(e) => {
                            self.record_builder(e);
                            ParsedExpr {
                                value: None,
                                kind: ExprKind::Other,
                            }
                        }
                    }
                } else {
                    ParsedExpr {
                        value: expr.value,
                        kind: ExprKind::SignedInt { f64_hint },
                    }
                }
            }
            ExprKind::UnsignedFloat(f) => {
                if is_minus {
                    let neg_f = -f;
                    match self.builder.float(neg_f) {
                        Ok(v) => ParsedExpr {
                            value: Some(v),
                            kind: ExprKind::SignedFloat(neg_f),
                        },
                        Err(e) => {
                            self.record_builder(e);
                            ParsedExpr {
                                value: None,
                                kind: ExprKind::Other,
                            }
                        }
                    }
                } else {
                    ParsedExpr {
                        value: expr.value,
                        kind: ExprKind::SignedFloat(f),
                    }
                }
            }
            ExprKind::UnsignedComplex(imag) => {
                if is_minus {
                    match self.builder.complex(-0.0, -imag) {
                        Ok(v) => ParsedExpr {
                            value: Some(v),
                            kind: ExprKind::Other,
                        },
                        Err(e) => {
                            self.record_builder(e);
                            ParsedExpr {
                                value: None,
                                kind: ExprKind::Other,
                            }
                        }
                    }
                } else {
                    ParsedExpr {
                        value: expr.value,
                        kind: ExprKind::Other,
                    }
                }
            }
            _ => {
                self.record_malformed(op_offset);
                ParsedExpr {
                    value: None,
                    kind: ExprKind::Other,
                }
            }
        }
    }

    fn apply_binop(
        &mut self,
        pending: PendingBinOp<B::Value>,
        rhs: ParsedExpr<B::Value>,
    ) -> ParsedExpr<B::Value> {
        if self.discarding() {
            return ParsedExpr {
                value: None,
                kind: ExprKind::Other,
            };
        }

        if let (Some(real_f64_hint), ExprKind::UnsignedComplex(imag)) =
            (pending.lhs.kind.is_real_num(), rhs.kind)
        {
            let real_val = pending.lhs.value.as_ref().expect("lhs value present");
            match self
                .builder
                .combine_complex(real_val, real_f64_hint, imag, pending.subtract)
            {
                Ok(combined) => ParsedExpr {
                    value: Some(combined),
                    kind: ExprKind::Other,
                },
                Err(e) => {
                    self.record_builder(e);
                    ParsedExpr {
                        value: None,
                        kind: ExprKind::Other,
                    }
                }
            }
        } else {
            self.record_malformed(pending.op_offset);
            ParsedExpr {
                value: None,
                kind: ExprKind::Other,
            }
        }
    }

    fn apply_postfix_check(
        &mut self,
        mut expr: ParsedExpr<B::Value>,
    ) -> Result<ParsedExpr<B::Value>, ParseError<B::Error>> {
        loop {
            match self.cur.kind {
                TokenKind::LParen => {
                    if expr.kind == ExprKind::BareSetName {
                        self.advance()?;
                        if self.cur.kind == TokenKind::RParen {
                            self.advance()?;
                            let val = if !self.discarding() {
                                match self.builder.empty_set() {
                                    Ok(v) => Some(v),
                                    Err(e) => {
                                        self.record_builder(e);
                                        None
                                    }
                                }
                            } else {
                                None
                            };
                            expr = ParsedExpr {
                                value: val,
                                kind: ExprKind::Other,
                            };
                            continue;
                        }
                        return Err(ParseError::NeedsFallback);
                    }
                    return Err(ParseError::NeedsFallback);
                }
                TokenKind::LBracket => return Err(ParseError::NeedsFallback),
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

    #[inline]
    fn finish_dict_opt(&mut self, dict: Option<B::DictBuilder>) -> Option<B::Value> {
        let d = dict?;
        if self.discarding() {
            return None;
        }
        match self.builder.finish_dict(d) {
            Ok(v) => Some(v),
            Err(e) => {
                self.record_builder(e);
                None
            }
        }
    }

    #[inline]
    fn finish_set_opt(&mut self, set: Option<B::SetBuilder>) -> Option<B::Value> {
        let s = set?;
        if self.discarding() {
            return None;
        }
        match self.builder.finish_set(s) {
            Ok(v) => Some(v),
            Err(e) => {
                self.record_builder(e);
                None
            }
        }
    }

    fn build_number(
        &mut self,
        raw: &str,
        offset: usize,
        negative_int: bool,
    ) -> Result<ParsedExpr<B::Value>, ParseError<B::Error>> {
        if self.discarding() {
            let mut discard = DiscardBuilder(self.builder);
            match parse_number(raw, offset, negative_int, &mut discard) {
                Ok(_) => {}
                Err(ParseError::Builder(e)) => self.record_builder(e),
                Err(e) => return Err(e),
            }
            return Ok(ParsedExpr {
                value: None,
                kind: ExprKind::Other,
            });
        }
        match parse_number(raw, offset, negative_int, self.builder) {
            Ok((val, nkind)) => Ok(ParsedExpr {
                value: Some(val),
                kind: match nkind {
                    NumericKind::Int { f64_hint } if negative_int => {
                        ExprKind::SignedInt { f64_hint }
                    }
                    NumericKind::Int { f64_hint } => ExprKind::UnsignedInt { f64_hint },
                    NumericKind::Float(f) => ExprKind::UnsignedFloat(f),
                    NumericKind::Imag(im) => ExprKind::UnsignedComplex(im),
                },
            }),
            Err(ParseError::Builder(e)) => {
                self.record_builder(e);
                Ok(ParsedExpr {
                    value: None,
                    kind: ExprKind::Other,
                })
            }
            Err(e) => Err(e),
        }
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
                let val = if !self.discarding() {
                    match self.builder.bool(true) {
                        Ok(v) => Some(v),
                        Err(e) => {
                            self.record_builder(e);
                            None
                        }
                    }
                } else {
                    None
                };
                Ok(ParsedExpr {
                    value: val,
                    kind: ExprKind::Other,
                })
            }
            TokenKind::False => {
                self.advance()?;
                let val = if !self.discarding() {
                    match self.builder.bool(false) {
                        Ok(v) => Some(v),
                        Err(e) => {
                            self.record_builder(e);
                            None
                        }
                    }
                } else {
                    None
                };
                Ok(ParsedExpr {
                    value: val,
                    kind: ExprKind::Other,
                })
            }
            TokenKind::None => {
                self.advance()?;
                let val = if !self.discarding() {
                    match self.builder.none() {
                        Ok(v) => Some(v),
                        Err(e) => {
                            self.record_builder(e);
                            None
                        }
                    }
                } else {
                    None
                };
                Ok(ParsedExpr {
                    value: val,
                    kind: ExprKind::Other,
                })
            }
            TokenKind::Ellipsis => {
                self.advance()?;
                let val = if !self.discarding() {
                    match self.builder.ellipsis() {
                        Ok(v) => Some(v),
                        Err(e) => {
                            self.record_builder(e);
                            None
                        }
                    }
                } else {
                    None
                };
                Ok(ParsedExpr {
                    value: val,
                    kind: ExprKind::Other,
                })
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
                Ok(ParsedExpr {
                    value: None,
                    kind: ExprKind::Other,
                })
            }
            _ => self.syntax_err(tok.offset, "invalid syntax"),
        }
    }

    fn parse_string_sequence(
        &mut self,
        first_piece: StringPiece,
    ) -> Result<ParsedExpr<B::Value>, ParseError<B::Error>> {
        self.advance()?;

        if !matches!(self.cur.kind, TokenKind::String(_) | TokenKind::FString) {
            if self.discarding() {
                let mut discard = DiscardBuilder(self.builder);
                let res = if first_piece.is_bytes {
                    decode_bytes_pieces(self.input, &[first_piece], &mut discard)
                } else {
                    decode_str_pieces(self.input, &[first_piece], &mut discard)
                };
                match res {
                    Ok(()) => {}
                    Err(ParseError::Builder(e)) if self.builder.is_syntax_like_error(&e) => {
                        return Err(ParseError::Builder(e));
                    }
                    Err(ParseError::Builder(e)) => self.record_builder(e),
                    Err(e) => return Err(e),
                }
                return Ok(ParsedExpr {
                    value: None,
                    kind: ExprKind::Other,
                });
            }
            let res = if first_piece.is_bytes {
                decode_bytes_pieces(self.input, &[first_piece], self.builder)
            } else {
                decode_str_pieces(self.input, &[first_piece], self.builder)
            };
            return match res {
                Ok(val) => Ok(ParsedExpr {
                    value: Some(val),
                    kind: ExprKind::Other,
                }),
                Err(ParseError::Builder(e)) if self.builder.is_syntax_like_error(&e) => {
                    Err(ParseError::Builder(e))
                }
                Err(ParseError::Builder(e)) => {
                    self.record_builder(e);
                    Ok(ParsedExpr {
                        value: None,
                        kind: ExprKind::Other,
                    })
                }
                Err(e) => Err(e),
            };
        }

        let mut pieces = Vec::with_capacity(4);
        pieces.push(first_piece);
        let expect_bytes = first_piece.is_bytes;

        while let TokenKind::String(piece) = self.cur.kind {
            if piece.is_bytes != expect_bytes {
                return self
                    .syntax_err(piece.token_offset, "cannot mix bytes and nonbytes literals");
            }
            pieces.push(piece);
            self.advance()?;
        }

        if self.cur.kind == TokenKind::FString {
            return Err(ParseError::NeedsFallback);
        }

        if self.discarding() {
            let mut discard = DiscardBuilder(self.builder);
            let res = if expect_bytes {
                decode_bytes_pieces(self.input, &pieces, &mut discard)
            } else {
                decode_str_pieces(self.input, &pieces, &mut discard)
            };
            match res {
                Ok(()) => {}
                Err(ParseError::Builder(e)) if self.builder.is_syntax_like_error(&e) => {
                    return Err(ParseError::Builder(e));
                }
                Err(ParseError::Builder(e)) => self.record_builder(e),
                Err(e) => return Err(e),
            }
            return Ok(ParsedExpr {
                value: None,
                kind: ExprKind::Other,
            });
        }

        let res = if expect_bytes {
            decode_bytes_pieces(self.input, &pieces, self.builder)
        } else {
            decode_str_pieces(self.input, &pieces, self.builder)
        };
        match res {
            Ok(val) => Ok(ParsedExpr {
                value: Some(val),
                kind: ExprKind::Other,
            }),
            Err(ParseError::Builder(e)) if self.builder.is_syntax_like_error(&e) => {
                Err(ParseError::Builder(e))
            }
            Err(ParseError::Builder(e)) => {
                self.record_builder(e);
                Ok(ParsedExpr {
                    value: None,
                    kind: ExprKind::Other,
                })
            }
            Err(e) => Err(e),
        }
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
