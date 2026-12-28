use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr;

use fastliteral_core::{offset_to_line_col, parse, Builder, ParseError, WarningKind};
use pyo3::exceptions::{PyKeyError, PySyntaxError, PyValueError};
use pyo3::ffi;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::PyString;

static AST_LITERAL_EVAL: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static GET_INT_MAX_STR_DIGITS: PyOnceLock<Py<PyAny>> = PyOnceLock::new();
static UNICODEDATA_LOOKUP: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

fn get_ast_literal_eval(py: Python<'_>) -> PyResult<&Bound<'_, PyAny>> {
    AST_LITERAL_EVAL
        .get_or_try_init(py, || {
            let m = py.import("ast")?;
            Ok(m.getattr("literal_eval")?.unbind())
        })
        .map(|obj| obj.bind(py))
}

fn get_int_max_str_digits_fn(py: Python<'_>) -> PyResult<&Bound<'_, PyAny>> {
    GET_INT_MAX_STR_DIGITS
        .get_or_try_init(py, || {
            let m = py.import("sys")?;
            Ok(m.getattr("get_int_max_str_digits")?.unbind())
        })
        .map(|obj| obj.bind(py))
}

fn get_unicodedata_lookup_fn(py: Python<'_>) -> PyResult<&Bound<'_, PyAny>> {
    UNICODEDATA_LOOKUP
        .get_or_try_init(py, || {
            let m = py.import("unicodedata")?;
            Ok(m.getattr("lookup")?.unbind())
        })
        .map(|obj| obj.bind(py))
}

fn fallback_ast_literal_eval<'py>(
    py: Python<'py>,
    node_or_string: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    get_ast_literal_eval(py)?.call1((node_or_string,))
}

/// Direct-mapped cache of dict key strings, so that records sharing the same keys share the
/// key objects and their cached hashes. A colliding key replaces the previous one.
struct KeyCache<'py> {
    /// Full hash and string of each cached key.
    slots: Vec<Option<(u64, Bound<'py, PyString>)>>,
}

impl<'py> KeyCache<'py> {
    const SLOTS: usize = 256;
    const MAX_KEY_LEN: usize = 64;

    #[inline]
    fn hash(key: &[u8]) -> u64 {
        const MULTIPLIER: u64 = 0x517c_c1b7_2722_0a95;
        let mut hash = key.len() as u64;
        for chunk in key.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            hash = (hash.rotate_left(5) ^ u64::from_le_bytes(word)).wrapping_mul(MULTIPLIER);
        }
        hash
    }

    fn get_or_create(&mut self, py: Python<'py>, key: &str) -> PyResult<Bound<'py, PyString>> {
        if self.slots.is_empty() {
            self.slots.resize(Self::SLOTS, None);
        }
        let hash = Self::hash(key.as_bytes());
        // The high bits are the best mixed ones.
        let slot = &mut self.slots[(hash >> (u64::BITS - Self::SLOTS.ilog2())) as usize];
        if let Some((cached_hash, cached)) = slot {
            if *cached_hash == hash && cached.to_str()? == key {
                return Ok(cached.clone());
            }
        }
        let created = PyString::from_bytes(py, key.as_bytes())?;
        *slot = Some((hash, created.clone()));
        Ok(created)
    }
}

struct PyBuilder<'a, 'py> {
    py: Python<'py>,
    input: &'a str,
    int_max_str_digits_cache: Option<usize>,
    /// Escape warnings held back until parsing ends, in increasing offset order.
    warnings: Vec<(WarningKind, usize)>,
    keys: KeyCache<'py>,
    /// Keys can only repeat across dicts, so the cache is unused until a second one starts.
    dicts_started: usize,
}

impl<'a, 'py> PyBuilder<'a, 'py> {
    #[inline]
    fn new(py: Python<'py>, input: &'a str) -> Self {
        Self {
            py,
            input,
            int_max_str_digits_cache: None,
            warnings: Vec::new(),
            keys: KeyCache { slots: Vec::new() },
            dicts_started: 0,
        }
    }

    /// Issues the recorded warnings with CPython's `<unknown>` filename and source line,
    /// turning a warning promoted to an error into `SyntaxError`.
    fn emit_warnings(&self) -> PyResult<()> {
        if self.warnings.is_empty() {
            return Ok(());
        }
        let py = self.py;
        let category = if py.version_info() >= (3, 12) {
            unsafe { ffi::PyExc_SyntaxWarning }
        } else {
            unsafe { ffi::PyExc_DeprecationWarning }
        };
        let bytes = self.input.as_bytes();
        let mut lineno: c_int = 1;
        let mut scanned = 0usize;
        for &(kind, offset) in &self.warnings {
            for i in scanned..offset {
                if bytes[i] == b'\r' || (bytes[i] == b'\n' && (i == 0 || bytes[i - 1] != b'\r')) {
                    lineno += 1;
                }
            }
            scanned = offset;

            let msg = match kind {
                WarningKind::InvalidEscape(ch) => format!("invalid escape sequence '\\{ch}'"),
                WarningKind::InvalidOctalEscape(val) => {
                    format!("invalid octal escape sequence '\\{val:o}'")
                }
            };
            let cmsg = CString::new(msg.as_str())?;
            let rc = unsafe {
                ffi::PyErr_WarnExplicit(
                    category,
                    cmsg.as_ptr(),
                    c"<unknown>".as_ptr(),
                    lineno,
                    ptr::null(),
                    ptr::null_mut(),
                )
            };
            if rc < 0 {
                let err = PyErr::fetch(py);
                let category = unsafe { Bound::from_borrowed_ptr(py, category) };
                if err.get_type(py).is(&category) {
                    let lc = offset_to_line_col(self.input, offset);
                    return Err(PySyntaxError::new_err((
                        msg,
                        ("<unknown>", lc.lineno, lc.col, lc.line_text.to_owned()),
                    )));
                }
                return Err(err);
            }
        }
        Ok(())
    }

    #[inline]
    unsafe fn own(&self, ptr: *mut ffi::PyObject) -> PyResult<Bound<'py, PyAny>> {
        Bound::from_owned_ptr_or_err(self.py, ptr)
    }

    #[inline]
    unsafe fn borrow(&self, ptr: *mut ffi::PyObject) -> Bound<'py, PyAny> {
        Bound::from_borrowed_ptr(self.py, ptr)
    }
}

impl<'a, 'py> Builder for PyBuilder<'a, 'py> {
    type Value = Bound<'py, PyAny>;
    type Error = PyErr;
    type SetBuilder = Bound<'py, PyAny>;
    type DictBuilder = Bound<'py, PyAny>;

    #[inline]
    fn none(&mut self) -> PyResult<Self::Value> {
        Ok(unsafe { self.borrow(ffi::Py_None()) })
    }

    #[inline]
    fn bool(&mut self, v: bool) -> PyResult<Self::Value> {
        Ok(unsafe { self.borrow(if v { ffi::Py_True() } else { ffi::Py_False() }) })
    }

    #[inline]
    fn ellipsis(&mut self) -> PyResult<Self::Value> {
        Ok(unsafe { self.borrow(ffi::Py_Ellipsis()) })
    }

    #[inline]
    fn int_i64(&mut self, v: i64) -> PyResult<Self::Value> {
        unsafe { self.own(ffi::PyLong_FromLongLong(v)) }
    }

    #[inline]
    fn int_u64(&mut self, v: u64) -> PyResult<Self::Value> {
        unsafe { self.own(ffi::PyLong_FromUnsignedLongLong(v)) }
    }

    fn int_big(
        &mut self,
        digits: &str,
        radix: u32,
        negative: bool,
        has_underscores: bool,
    ) -> PyResult<Self::Value> {
        let mut stack_buf = [0u8; 256];
        let needed = digits.len() + usize::from(negative) + 1;

        if needed <= stack_buf.len() {
            let mut n = 0usize;
            if negative {
                stack_buf[n] = b'-';
                n += 1;
            }
            if has_underscores {
                for &b in digits.as_bytes() {
                    if b != b'_' {
                        stack_buf[n] = b;
                        n += 1;
                    }
                }
            } else {
                stack_buf[n..n + digits.len()].copy_from_slice(digits.as_bytes());
                n += digits.len();
            }
            stack_buf[n] = 0;
            return unsafe {
                self.own(ffi::PyLong_FromString(
                    stack_buf.as_ptr() as *const c_char,
                    ptr::null_mut(),
                    radix as c_int,
                ))
            };
        }

        let mut heap_buf = Vec::with_capacity(needed);
        if negative {
            heap_buf.push(b'-');
        }
        if has_underscores {
            for &b in digits.as_bytes() {
                if b != b'_' {
                    heap_buf.push(b);
                }
            }
        } else {
            heap_buf.extend_from_slice(digits.as_bytes());
        }
        heap_buf.push(0);
        unsafe {
            self.own(ffi::PyLong_FromString(
                heap_buf.as_ptr() as *const c_char,
                ptr::null_mut(),
                radix as c_int,
            ))
        }
    }

    #[inline]
    fn neg_int(&mut self, v: Self::Value) -> PyResult<Self::Value> {
        unsafe { self.own(ffi::PyNumber_Negative(v.as_ptr())) }
    }

    #[inline]
    fn float(&mut self, v: f64) -> PyResult<Self::Value> {
        unsafe { self.own(ffi::PyFloat_FromDouble(v)) }
    }

    #[inline]
    fn complex(&mut self, real: f64, imag: f64) -> PyResult<Self::Value> {
        unsafe { self.own(ffi::PyComplex_FromDoubles(real, imag)) }
    }

    #[inline]
    fn combine_complex(
        &mut self,
        real_val: &Self::Value,
        real_f64_hint: Option<f64>,
        imag: f64,
        subtract: bool,
    ) -> PyResult<Self::Value> {
        let r = match real_f64_hint {
            Some(f) => f,
            None => unsafe {
                let d = ffi::PyLong_AsDouble(real_val.as_ptr());
                if d == -1.0 && !ffi::PyErr_Occurred().is_null() {
                    return Err(PyErr::fetch(self.py));
                }
                d
            },
        };
        let (re, im) = if subtract {
            let im = if self.py.version_info() >= (3, 14) {
                -imag
            } else {
                0.0 - imag
            };
            (r - 0.0, im)
        } else {
            (r + 0.0, 0.0 + imag)
        };
        unsafe { self.own(ffi::PyComplex_FromDoubles(re, im)) }
    }

    #[inline]
    fn str(&mut self, s: &str) -> PyResult<Self::Value> {
        unsafe {
            self.own(ffi::PyUnicode_FromStringAndSize(
                s.as_ptr() as *const c_char,
                s.len() as ffi::Py_ssize_t,
            ))
        }
    }

    #[inline]
    fn key_str(&mut self, s: &str) -> PyResult<Self::Value> {
        // Comparing a cached non-ASCII key would make CPython store a UTF-8 copy of it.
        if self.dicts_started < 2 || s.len() > KeyCache::MAX_KEY_LEN || !s.is_ascii() {
            return self.str(s);
        }
        Ok(self.keys.get_or_create(self.py, s)?.into_any())
    }

    fn str_codepoints(&mut self, codepoints: &[u32]) -> PyResult<Self::Value> {
        unsafe {
            self.own(ffi::PyUnicode_FromKindAndData(
                ffi::PyUnicode_4BYTE_KIND as c_int,
                codepoints.as_ptr() as *const c_void,
                codepoints.len() as ffi::Py_ssize_t,
            ))
        }
    }

    #[inline]
    fn bytes(&mut self, b: &[u8]) -> PyResult<Self::Value> {
        unsafe {
            self.own(ffi::PyBytes_FromStringAndSize(
                b.as_ptr() as *const c_char,
                b.len() as ffi::Py_ssize_t,
            ))
        }
    }

    #[inline]
    fn list(&mut self, items: Vec<Self::Value>) -> PyResult<Self::Value> {
        let list = unsafe { self.own(ffi::PyList_New(items.len() as ffi::Py_ssize_t))? };
        let list_ptr = list.as_ptr();
        for (i, item) in items.into_iter().enumerate() {
            unsafe {
                ffi::PyList_SET_ITEM(list_ptr, i as ffi::Py_ssize_t, item.into_ptr());
            }
        }
        Ok(list)
    }

    #[inline]
    fn tuple(&mut self, items: Vec<Self::Value>) -> PyResult<Self::Value> {
        let tuple = unsafe { self.own(ffi::PyTuple_New(items.len() as ffi::Py_ssize_t))? };
        let tuple_ptr = tuple.as_ptr();
        for (i, item) in items.into_iter().enumerate() {
            unsafe {
                ffi::PyTuple_SET_ITEM(tuple_ptr, i as ffi::Py_ssize_t, item.into_ptr());
            }
        }
        Ok(tuple)
    }

    #[inline]
    fn empty_set(&mut self) -> PyResult<Self::Value> {
        unsafe { self.own(ffi::PySet_New(ptr::null_mut())) }
    }

    #[inline]
    fn begin_set(&mut self) -> PyResult<Self::SetBuilder> {
        unsafe { self.own(ffi::PySet_New(ptr::null_mut())) }
    }

    #[inline]
    fn set_add(&mut self, set: &mut Self::SetBuilder, item: Self::Value) -> PyResult<()> {
        let rc = unsafe { ffi::PySet_Add(set.as_ptr(), item.as_ptr()) };
        if rc < 0 {
            Err(PyErr::fetch(self.py))
        } else {
            Ok(())
        }
    }

    #[inline]
    fn finish_set(&mut self, set: Self::SetBuilder) -> PyResult<Self::Value> {
        Ok(set)
    }

    #[inline]
    fn begin_dict(&mut self) -> PyResult<Self::DictBuilder> {
        self.dicts_started += 1;
        unsafe { self.own(ffi::PyDict_New()) }
    }

    #[inline]
    fn dict_set_item(
        &mut self,
        dict: &mut Self::DictBuilder,
        key: Self::Value,
        val: Self::Value,
    ) -> PyResult<()> {
        let rc = unsafe { ffi::PyDict_SetItem(dict.as_ptr(), key.as_ptr(), val.as_ptr()) };
        if rc < 0 {
            Err(PyErr::fetch(self.py))
        } else {
            Ok(())
        }
    }

    #[inline]
    fn finish_dict(&mut self, dict: Self::DictBuilder) -> PyResult<Self::Value> {
        Ok(dict)
    }

    fn int_max_str_digits(&mut self) -> PyResult<usize> {
        if let Some(cached) = self.int_max_str_digits_cache {
            return Ok(cached);
        }
        let limit: usize = get_int_max_str_digits_fn(self.py)?.call0()?.extract()?;
        self.int_max_str_digits_cache = Some(limit);
        Ok(limit)
    }

    fn lookup_unicode_name(&mut self, name: &str) -> PyResult<Option<char>> {
        let lookup = get_unicodedata_lookup_fn(self.py)?;
        match lookup.call1((name,)) {
            Ok(obj) => {
                // `lookup` also resolves named sequences, which `\N{...}` rejects.
                let mut chars = obj.cast::<PyString>()?.to_str()?.chars();
                Ok(chars.next().filter(|_| chars.next().is_none()))
            }
            Err(err) if err.is_instance_of::<PyKeyError>(self.py) => Ok(None),
            Err(err) => Err(err),
        }
    }

    fn warn(&mut self, kind: WarningKind, offset: usize) {
        self.warnings.push((kind, offset));
    }
}

/// Evaluate an expression node or a string containing only a Python literal expression.
///
/// The string or node provided may only consist of the following Python literal
/// structures: strings, bytes, numbers, tuples, lists, dicts, sets, booleans,
/// ``None``, and ``Ellipsis``.
///
/// Drop-in compatible with :func:`ast.literal_eval`, implemented as a single-pass
/// Rust parser that builds Python objects directly without constructing an intermediate AST.
#[pyfunction]
#[pyo3(signature = (node_or_string, /))]
fn literal_eval<'py>(
    py: Python<'py>,
    node_or_string: &Bound<'py, PyAny>,
) -> PyResult<Bound<'py, PyAny>> {
    let Ok(py_str) = node_or_string.cast::<PyString>() else {
        return fallback_ast_literal_eval(py, node_or_string);
    };
    let s = py_str.to_str()?;
    let mut builder = PyBuilder::new(py, s);

    let result = parse(s, &mut builder);
    // The fallback re-parses the input and issues its own warnings.
    if !matches!(result, Err(ParseError::NeedsFallback)) {
        builder.emit_warnings()?;
    }

    match result {
        Ok(val) => Ok(val),
        Err(ParseError::NeedsFallback) => fallback_ast_literal_eval(py, node_or_string),
        Err(ParseError::Builder(err)) => Err(err),
        Err(ParseError::Malformed { offset }) => {
            let lc = offset_to_line_col(s, offset);
            Err(PyValueError::new_err(format!(
                "malformed node or string on line {}",
                lc.lineno
            )))
        }
        Err(ParseError::Syntax { offset, message }) => {
            if message == "source code string cannot contain null bytes" {
                return Err(PySyntaxError::new_err(message.into_owned()));
            }
            let lc = offset_to_line_col(s, offset);
            let details = ("<unknown>", lc.lineno, lc.col, lc.line_text.to_owned());
            if message == "unexpected indent" {
                let exc_type = unsafe { Bound::from_borrowed_ptr(py, ffi::PyExc_IndentationError) };
                let exc_obj = exc_type.call1((message.into_owned(), details))?;
                Err(PyErr::from_value(exc_obj))
            } else {
                Err(PySyntaxError::new_err((message.into_owned(), details)))
            }
        }
    }
}

#[pymodule(gil_used = false)]
mod _fastliteral {
    #[pymodule_export]
    use super::literal_eval;
}
