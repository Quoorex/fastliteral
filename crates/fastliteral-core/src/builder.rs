/// Warnings emitted while decoding Python string or bytes literals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarningKind {
    /// Unknown backslash escape sequence such as `\d` in a non-raw string or `\u` in `bytes`.
    InvalidEscape(char),
    /// Octal escape value above `0o377` (`255`), e.g. `\400` or `\777`.
    InvalidOctalEscape(u16),
}

/// Sink trait decoupling Python literal parsing from object construction.
///
/// Implementations are monomorphized at compile time (`<B: Builder>`),
/// avoiding dynamic dispatch while keeping `fastliteral-core` independent of PyO3.
pub trait Builder {
    /// Constructed value type (e.g. `Py<PyAny>` / `Bound<'py, PyAny>` or [`crate::Value`]).
    type Value;
    /// Builder error type (e.g. `PyErr` or `std::convert::Infallible`).
    type Error;
    /// Incremental builder handle for sets.
    type SetBuilder;
    /// Incremental builder handle for dicts.
    type DictBuilder;

    fn none(&mut self) -> Result<Self::Value, Self::Error>;
    fn bool(&mut self, v: bool) -> Result<Self::Value, Self::Error>;
    fn ellipsis(&mut self) -> Result<Self::Value, Self::Error>;

    fn int_i64(&mut self, v: i64) -> Result<Self::Value, Self::Error>;
    fn int_u64(&mut self, v: u64) -> Result<Self::Value, Self::Error>;
    fn int_big(
        &mut self,
        digits: &str,
        radix: u32,
        negative: bool,
        has_underscores: bool,
    ) -> Result<Self::Value, Self::Error>;
    fn neg_int(&mut self, v: Self::Value) -> Result<Self::Value, Self::Error>;

    fn float(&mut self, v: f64) -> Result<Self::Value, Self::Error>;
    fn complex(&mut self, real: f64, imag: f64) -> Result<Self::Value, Self::Error>;

    /// Combines a real `int` or `float` value with an imaginary component `imag * j`
    /// using Python's exact `(real + imag*j)` or `(real - imag*j)` semantics.
    ///
    /// `real_f64_hint` is `Some(f)` for floats and small integers; for arbitrary-precision
    /// integers it is `None`, letting Python builders use `PyLong_AsDouble` and raise
    /// `OverflowError` when exceeding `f64::MAX`.
    fn combine_complex(
        &mut self,
        real_val: &Self::Value,
        real_f64_hint: Option<f64>,
        imag: f64,
        subtract: bool,
    ) -> Result<Self::Value, Self::Error>;

    fn str(&mut self, s: &str) -> Result<Self::Value, Self::Error>;
    /// Builds a string that is used as a dict key, which implementations may deduplicate.
    fn key_str(&mut self, s: &str) -> Result<Self::Value, Self::Error> {
        self.str(s)
    }
    /// Builds a Python string from raw Unicode scalar/surrogate code points (cold path).
    fn str_codepoints(&mut self, codepoints: &[u32]) -> Result<Self::Value, Self::Error>;
    fn bytes(&mut self, b: &[u8]) -> Result<Self::Value, Self::Error>;

    fn list(&mut self, items: Vec<Self::Value>) -> Result<Self::Value, Self::Error>;
    fn tuple(&mut self, items: Vec<Self::Value>) -> Result<Self::Value, Self::Error>;

    fn empty_set(&mut self) -> Result<Self::Value, Self::Error>;
    fn begin_set(&mut self) -> Result<Self::SetBuilder, Self::Error>;
    fn set_add(&mut self, set: &mut Self::SetBuilder, item: Self::Value)
        -> Result<(), Self::Error>;
    fn finish_set(&mut self, set: Self::SetBuilder) -> Result<Self::Value, Self::Error>;

    fn begin_dict(&mut self) -> Result<Self::DictBuilder, Self::Error>;
    fn dict_set_item(
        &mut self,
        dict: &mut Self::DictBuilder,
        key: Self::Value,
        val: Self::Value,
    ) -> Result<(), Self::Error>;
    fn finish_dict(&mut self, dict: Self::DictBuilder) -> Result<Self::Value, Self::Error>;

    /// Returns CPython's active `sys.get_int_max_str_digits()` limit (`0` disables limit).
    /// Only invoked when a decimal integer literal has at least 640 digits.
    fn int_max_str_digits(&mut self) -> Result<usize, Self::Error> {
        Ok(4300)
    }

    /// Resolves a `\N{name}` Unicode character name escape.
    fn lookup_unicode_name(&mut self, name: &str) -> Result<Option<char>, Self::Error> {
        #[cfg(feature = "unicode-names")]
        {
            Ok(unicode_names2::character(name))
        }
        #[cfg(not(feature = "unicode-names"))]
        {
            let _ = name;
            Ok(None)
        }
    }

    /// Records a warning for the first invalid escape sequence of a string or bytes literal.
    ///
    /// Called in increasing `offset` order. Implementations should hold warnings back until
    /// parsing ends and drop them on [`crate::ParseError::NeedsFallback`], since the fallback
    /// parser reports its own.
    fn warn(&mut self, _kind: WarningKind, _offset: usize) {}
}
