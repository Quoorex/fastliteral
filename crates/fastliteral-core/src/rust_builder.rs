use std::convert::Infallible;

use crate::builder::{Builder, WarningKind};

/// Pure-Rust representation of parsed Python literals for testing, fuzzing, and benchmarking.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    None,
    Bool(bool),
    Ellipsis,
    Int(i64),
    BigInt {
        negative: bool,
        radix: u32,
        digits: String,
    },
    Float(f64),
    Complex(f64, f64),
    Str(String),
    SurrogateStr(Vec<u32>),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Tuple(Vec<Value>),
    Set(Vec<Value>),
    Dict(Vec<(Value, Value)>),
}

/// Reference [`Builder`] producing [`Value`] trees without any Python runtime dependency.
#[derive(Debug, Clone)]
pub struct RustBuilder {
    /// Emulated `sys.get_int_max_str_digits()` limit (`0` disables the check).
    pub int_max_str_digits: usize,
    /// Warnings collected during parsing.
    pub warnings: Vec<(WarningKind, usize)>,
}

impl Default for RustBuilder {
    fn default() -> Self {
        Self {
            int_max_str_digits: 4300,
            warnings: Vec::new(),
        }
    }
}

impl RustBuilder {
    pub fn new(int_max_str_digits: usize) -> Self {
        Self {
            int_max_str_digits,
            warnings: Vec::new(),
        }
    }
}

impl Builder for RustBuilder {
    type Value = Value;
    type Error = Infallible;
    type SetBuilder = Vec<Value>;
    type DictBuilder = Vec<(Value, Value)>;

    fn none(&mut self) -> Result<Self::Value, Self::Error> {
        Ok(Value::None)
    }

    fn bool(&mut self, v: bool) -> Result<Self::Value, Self::Error> {
        Ok(Value::Bool(v))
    }

    fn ellipsis(&mut self) -> Result<Self::Value, Self::Error> {
        Ok(Value::Ellipsis)
    }

    fn int_i64(&mut self, v: i64) -> Result<Self::Value, Self::Error> {
        Ok(Value::Int(v))
    }

    fn int_u64(&mut self, v: u64) -> Result<Self::Value, Self::Error> {
        if let Ok(signed) = i64::try_from(v) {
            Ok(Value::Int(signed))
        } else {
            Ok(Value::BigInt {
                negative: false,
                radix: 10,
                digits: v.to_string(),
            })
        }
    }

    fn int_big(
        &mut self,
        digits: &str,
        radix: u32,
        negative: bool,
        has_underscores: bool,
    ) -> Result<Self::Value, Self::Error> {
        let clean = if has_underscores {
            digits.chars().filter(|&c| c != '_').collect()
        } else {
            digits.to_owned()
        };
        Ok(Value::BigInt {
            negative,
            radix,
            digits: clean,
        })
    }

    fn neg_int(&mut self, v: Self::Value) -> Result<Self::Value, Self::Error> {
        match v {
            Value::Int(i) => match i.checked_neg() {
                Some(neg) => Ok(Value::Int(neg)),
                None => Ok(Value::BigInt {
                    negative: true,
                    radix: 10,
                    digits: (i as i128).abs().to_string(),
                }),
            },
            Value::BigInt {
                negative,
                radix,
                digits,
            } => Ok(Value::BigInt {
                negative: !negative,
                radix,
                digits,
            }),
            other => Ok(other),
        }
    }

    fn float(&mut self, v: f64) -> Result<Self::Value, Self::Error> {
        Ok(Value::Float(v))
    }

    fn complex(&mut self, real: f64, imag: f64) -> Result<Self::Value, Self::Error> {
        Ok(Value::Complex(real, imag))
    }

    fn combine_complex(
        &mut self,
        real_val: &Self::Value,
        real_f64_hint: Option<f64>,
        imag: f64,
        subtract: bool,
    ) -> Result<Self::Value, Self::Error> {
        let real = real_f64_hint.unwrap_or_else(|| match real_val {
            Value::Int(i) => *i as f64,
            Value::Float(f) => *f,
            Value::BigInt {
                negative,
                radix,
                digits,
            } => {
                let mut acc = 0.0f64;
                let base = *radix as f64;
                for b in digits.bytes() {
                    let d = (b as char).to_digit(*radix).unwrap_or(0) as f64;
                    acc = acc * base + d;
                }
                if *negative {
                    -acc
                } else {
                    acc
                }
            }
            _ => 0.0,
        });
        if subtract {
            Ok(Value::Complex(real - 0.0, 0.0 - imag))
        } else {
            Ok(Value::Complex(real + 0.0, 0.0 + imag))
        }
    }

    fn str(&mut self, s: &str) -> Result<Self::Value, Self::Error> {
        Ok(Value::Str(s.to_owned()))
    }

    fn str_codepoints(&mut self, codepoints: &[u32]) -> Result<Self::Value, Self::Error> {
        Ok(Value::SurrogateStr(codepoints.to_vec()))
    }

    fn bytes(&mut self, b: &[u8]) -> Result<Self::Value, Self::Error> {
        Ok(Value::Bytes(b.to_vec()))
    }

    fn list(&mut self, items: Vec<Self::Value>) -> Result<Self::Value, Self::Error> {
        Ok(Value::List(items))
    }

    fn tuple(&mut self, items: Vec<Self::Value>) -> Result<Self::Value, Self::Error> {
        Ok(Value::Tuple(items))
    }

    fn empty_set(&mut self) -> Result<Self::Value, Self::Error> {
        Ok(Value::Set(Vec::new()))
    }

    fn begin_set(&mut self) -> Result<Self::SetBuilder, Self::Error> {
        Ok(Vec::new())
    }

    fn set_add(
        &mut self,
        set: &mut Self::SetBuilder,
        item: Self::Value,
    ) -> Result<(), Self::Error> {
        set.push(item);
        Ok(())
    }

    fn finish_set(&mut self, set: Self::SetBuilder) -> Result<Self::Value, Self::Error> {
        Ok(Value::Set(set))
    }

    fn begin_dict(&mut self) -> Result<Self::DictBuilder, Self::Error> {
        Ok(Vec::new())
    }

    fn dict_set_item(
        &mut self,
        dict: &mut Self::DictBuilder,
        key: Self::Value,
        val: Self::Value,
    ) -> Result<(), Self::Error> {
        dict.push((key, val));
        Ok(())
    }

    fn finish_dict(&mut self, dict: Self::DictBuilder) -> Result<Self::Value, Self::Error> {
        Ok(Value::Dict(dict))
    }

    fn int_max_str_digits(&mut self) -> Result<usize, Self::Error> {
        Ok(self.int_max_str_digits)
    }

    fn warn(&mut self, kind: WarningKind, offset: usize) -> Result<(), Self::Error> {
        self.warnings.push((kind, offset));
        Ok(())
    }
}
