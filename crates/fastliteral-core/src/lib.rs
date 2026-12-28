//! Pure-Rust, zero-PyO3 single-pass parser for Python literal expressions.
//!
//! Decouples lexing and recursive-descent parsing from object construction via
//! the monomorphized [`Builder`] trait, enabling standalone fuzzing, benchmarking,
//! and unit testing without a Python interpreter.

mod builder;
mod error;
mod lexer;
mod number;
mod parser;
mod rust_builder;
mod scan;
mod string;

use std::convert::Infallible;

pub use builder::{Builder, WarningKind};
pub use error::{offset_to_line_col, LineCol, ParseError};
pub use lexer::MAX_PAREN_DEPTH;
pub use rust_builder::{RustBuilder, Value};

/// Parses a Python literal expression string directly into `B::Value` in a single pass.
pub fn parse<B: Builder>(input: &str, builder: &mut B) -> Result<B::Value, ParseError<B::Error>> {
    parser::Parser::new(input, builder)?.parse_eval()
}

/// Convenience helper that parses a Python literal into a pure-Rust [`Value`] tree.
pub fn parse_to_value(input: &str) -> Result<Value, ParseError<Infallible>> {
    let mut builder = RustBuilder::default();
    parse(input, &mut builder)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(input: &str) -> Value {
        parse_to_value(input).unwrap_or_else(|e| panic!("expected ok for {input:?}, got {e}"))
    }

    #[test]
    fn scalars_and_singletons() {
        assert_eq!(ok("None"), Value::None);
        assert_eq!(ok("True"), Value::Bool(true));
        assert_eq!(ok("False"), Value::Bool(false));
        assert_eq!(ok("..."), Value::Ellipsis);
        assert_eq!(ok("0"), Value::Int(0));
        assert_eq!(ok("00_00"), Value::Int(0));
        assert_eq!(ok("1_000"), Value::Int(1000));
        assert_eq!(ok("-9223372036854775808"), Value::Int(i64::MIN));
        assert_eq!(ok("0o17"), Value::Int(15));
        assert_eq!(ok("0x_ff"), Value::Int(255));
        assert_eq!(ok("0b1010_0101"), Value::Int(0b1010_0101));
        assert_eq!(ok("-(42)"), Value::Int(-42));
        assert_eq!(ok("1e999"), Value::Float(f64::INFINITY));
        assert_eq!(ok("-0.0"), Value::Float(-0.0));
        assert_eq!(ok(".5"), Value::Float(0.5));
        assert_eq!(ok("5."), Value::Float(5.0));
    }

    #[test]
    fn complex_rules() {
        assert_eq!(ok("1+2j"), Value::Complex(1.0, 2.0));
        assert_eq!(ok("-1-2j"), Value::Complex(-1.0, -2.0));
        assert_eq!(ok("(-1)+(2j)"), Value::Complex(-1.0, 2.0));
        assert_eq!(ok("(1)-(2j)"), Value::Complex(1.0, -2.0));

        assert!(matches!(
            parse_to_value("2j+1"),
            Err(ParseError::Malformed { .. })
        ));
        assert!(matches!(
            parse_to_value("1+2"),
            Err(ParseError::Malformed { .. })
        ));
        assert!(matches!(
            parse_to_value("1+(-2j)"),
            Err(ParseError::Malformed { .. })
        ));
        assert!(matches!(
            parse_to_value("-(1+2j)"),
            Err(ParseError::Malformed { .. })
        ));
    }

    #[test]
    fn strings_bytes_and_escapes() {
        assert_eq!(ok("'hello'"), Value::Str("hello".into()));
        assert_eq!(ok("'a' \"b\""), Value::Str("ab".into()));
        assert_eq!(ok("u'x'"), Value::Str("x".into()));
        assert_eq!(ok("R'\\n'"), Value::Str("\\n".into()));
        assert_eq!(ok("'\\N{EM DASH}'"), Value::Str("—".into()));
        assert_eq!(ok("b'\\xff'"), Value::Bytes(vec![0xff]));
        assert_eq!(ok("rb'\\x'"), Value::Bytes(b"\\x".to_vec()));
        assert_eq!(ok("\"\"\"a\r\nb\"\"\""), Value::Str("a\nb".into()));
        assert_eq!(ok("r\"\"\"a\r\nb\"\"\""), Value::Str("a\nb".into()));
        assert_eq!(ok("\"\\ud800\""), Value::SurrogateStr(vec![0xd800]));

        let mut b = RustBuilder::default();
        assert_eq!(parse(r"'\d'", &mut b).unwrap(), Value::Str("\\d".into()));
        assert_eq!(b.warnings.len(), 1);
        assert_eq!(b.warnings[0].0, WarningKind::InvalidEscape('d'));

        let mut b2 = RustBuilder::default();
        assert_eq!(
            parse(r"b'\xff\N{DASH}'", &mut b2).unwrap(),
            Value::Bytes(b"\xff\\N{DASH}".to_vec())
        );
        assert_eq!(b2.warnings.len(), 1);
        assert_eq!(b2.warnings[0].0, WarningKind::InvalidEscape('N'));

        let mut b3 = RustBuilder::default();
        assert_eq!(parse(r"'\400'", &mut b3).unwrap(), Value::Str("Ā".into()));
        assert_eq!(b3.warnings[0].0, WarningKind::InvalidOctalEscape(0o400));

        assert!(matches!(
            parse_to_value("'a' b'b'"),
            Err(ParseError::Syntax { .. })
        ));
        assert!(matches!(
            parse_to_value("b'é'"),
            Err(ParseError::Syntax { .. })
        ));
    }

    #[test]
    fn containers_and_top_level() {
        assert_eq!(ok("set()"), Value::Set(vec![]));
        assert_eq!(ok("set ( )"), Value::Set(vec![]));
        assert_eq!(ok("(set)()"), Value::Set(vec![]));
        assert_eq!(ok("[1,]"), Value::List(vec![Value::Int(1)]));
        assert_eq!(ok("(1)"), Value::Int(1));
        assert_eq!(ok("(1,)"), Value::Tuple(vec![Value::Int(1)]));
        assert_eq!(ok("()"), Value::Tuple(vec![]));
        assert_eq!(ok("1, 2"), Value::Tuple(vec![Value::Int(1), Value::Int(2)]));
        assert_eq!(
            ok("{'a': [1, 2], 'b': (True, None)}"),
            Value::Dict(vec![
                (
                    Value::Str("a".into()),
                    Value::List(vec![Value::Int(1), Value::Int(2)]),
                ),
                (
                    Value::Str("b".into()),
                    Value::Tuple(vec![Value::Bool(true), Value::None]),
                ),
            ])
        );
    }

    #[test]
    fn whitespace_comments_and_continuations() {
        assert_eq!(ok("  1"), Value::Int(1));
        assert_eq!(ok("\t1"), Value::Int(1));
        assert_eq!(ok("\n1"), Value::Int(1));
        assert_eq!(ok("1 # comment"), Value::Int(1));
        assert_eq!(
            ok("(1,\n 2)"),
            Value::Tuple(vec![Value::Int(1), Value::Int(2)])
        );
        assert_eq!(ok("1 \\\n + 2j"), Value::Complex(1.0, 2.0));
        assert_eq!(ok("\\\n0"), Value::Int(0));
        assert_eq!(ok("+\\\n 0"), Value::Int(0));
        assert!(matches!(
            parse_to_value(" \\\n 0"),
            Err(ParseError::Syntax { .. })
        ));
        assert!(matches!(
            parse_to_value("\n  1"),
            Err(ParseError::Syntax { .. })
        ));
        assert!(matches!(
            parse_to_value("\x001"),
            Err(ParseError::Syntax { .. })
        ));
    }

    #[test]
    fn limits_and_two_phase_errors() {
        let ok_depth = format!("{}1{}", "(".repeat(200), ")".repeat(200));
        assert_eq!(ok(&ok_depth), Value::Int(1));

        let bad_depth = format!("{}1{}", "(".repeat(201), ")".repeat(201));
        assert!(matches!(
            parse_to_value(&bad_depth),
            Err(ParseError::Syntax { .. })
        ));

        // Iterative unary parser handles huge chains without stack overflow.
        let deep_unary = format!("{}1", "-".repeat(50_000));
        assert!(matches!(
            parse_to_value(&deep_unary),
            Err(ParseError::Malformed { .. })
        ));

        // Digit limit
        let big_dec = "1".repeat(4301);
        assert!(matches!(
            parse_to_value(&big_dec),
            Err(ParseError::Syntax { .. })
        ));
        let zeros = "0".repeat(4301);
        assert_eq!(ok(&zeros), Value::Int(0));

        // SyntaxError must win over earlier Malformed ValueError.
        assert!(matches!(
            parse_to_value("[1, --5, 2+]"),
            Err(ParseError::Syntax { .. })
        ));
        assert!(matches!(
            parse_to_value("[1, --5, 01]"),
            Err(ParseError::Syntax { .. })
        ));
        assert!(matches!(
            parse_to_value("--5"),
            Err(ParseError::Malformed { .. })
        ));
        assert!(matches!(
            parse_to_value("-True"),
            Err(ParseError::Malformed { .. })
        ));
        assert!(matches!(
            parse_to_value("+(-1)"),
            Err(ParseError::Malformed { .. })
        ));
        assert!(matches!(
            parse_to_value("-(-1)"),
            Err(ParseError::Malformed { .. })
        ));
    }
}
