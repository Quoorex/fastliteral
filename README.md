<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="assets/banner-light.svg">
  <img alt="fastliteral" src="assets/banner-light.svg" width="560">
</picture>

<p>
  <a href="https://github.com/Quoorex/fastliteral/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/Quoorex/fastliteral/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/Quoorex/fastliteral/actions/workflows/fuzz.yml"><img alt="Fuzzing" src="https://github.com/Quoorex/fastliteral/actions/workflows/fuzz.yml/badge.svg"></a>
  <a href="https://github.com/Quoorex/fastliteral/blob/main/LICENSE-MIT"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue"></a>
</p>

</div>

`fastliteral` is a drop-in replacement for Python's `ast.literal_eval`, written in Rust.

CPython's `ast.literal_eval` invokes the full Python parser to materialize an intermediate AST and then traverses every node in Python. `fastliteral` parses the input string and constructs Python objects directly in a single pass, avoiding AST allocation and Python dispatch overhead. It targets Python literal data that cannot use JSON directly, such as tuples, sets, `bytes`, large integers, complex numbers, and `repr()` logs.

## Install

```bash
pip install fastliteral
```

Or with `uv`:

```bash
uv add fastliteral
```

Supports Python 3.11+ (tested on CPython 3.11–3.14, including free-threaded 3.14t).

## Usage

```python
from fastliteral import literal_eval

data = literal_eval("{'layers': (None, 512), 'tags': {'fp16', 'encoder'}, 'blob': b'\\x00\\xff'}")
# {'layers': (None, 512), 'tags': {'fp16', 'encoder'}, 'blob': b'\x00\xff'}
```

The public API intentionally matches `ast.literal_eval(node_or_string, /)`. Pre-parsed `ast.AST` nodes and non-`str` inputs are forwarded directly to `ast.literal_eval`. Type stubs ([`__init__.pyi`](python/fastliteral/__init__.pyi)) and a PEP 561 [`py.typed`](python/fastliteral/py.typed) marker are included.

## Benchmarks

Measured using [`pyperf`](https://pyperf.readthedocs.io/) (`python -m bench.run --fast`) and `tracemalloc` on Python 3.13.18, Linux 7.3.5 (`x86_64`), AMD Ryzen 7 7840HS:

| Dataset | Payload | `ast.literal_eval` | `fastliteral` | Speedup | `eval` | `json.loads` | `pickle.loads` | PyMem Peak (`ast` -> `fastliteral`) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| [`small`](bench/datasets.py) | 8.7 KiB | 3.327 ms | **154.3 us** | **21.6x** | 3.123 ms | n/a | n/a | 249.2 KiB -> **0.3 KiB** |
| [`nested`](bench/datasets.py) | 37.6 KiB | 9.423 ms | **492.2 us** | **19.1x** | 7.027 ms | 302.8 us | 128.6 us | 5.97 MiB -> **263.3 KiB** |
| [`strings`](bench/datasets.py) | 19.7 KiB | 515.2 us | **77.8 us** | **6.6x** | 911.4 us | n/a | n/a | 487.2 KiB -> **50.4 KiB** |
| [`numbers`](bench/datasets.py) | 9.3 KiB | 3.026 ms | **148.9 us** | **20.3x** | 1.957 ms | n/a | n/a | 915.0 KiB -> **20.2 KiB** |
| [`real`](bench/datasets.py) | 30.3 KiB | 13.897 ms | **640.5 us** | **21.7x** | 9.158 ms | n/a | 79.3 us | 3.52 MiB -> **167.7 KiB** |

`PyMem Peak` measures Python allocator usage via `tracemalloc` (`PyMem_*` and Python objects). Skipping the intermediate AST cuts Python heap churn from 5.97 MiB down to 263.3 KiB on `nested`.

Pure-Rust parser throughput measured directly on [`crates/fastliteral-core`](crates/fastliteral-core/benches/parse_bench.rs) with Criterion (`cargo bench -p fastliteral-core --bench parse_bench -- --quick`):

| Benchmark | Median Time | Throughput |
|---|---:|---:|
| `fastliteral_core/small` | 555.10 ns | 30.92 MiB/s |
| `fastliteral_core/nested` | 273.25 us | 36.25 MiB/s |
| `fastliteral_core/strings` | 123.07 us | 82.84 MiB/s |
| `fastliteral_core/numbers` | 263.95 us | 48.41 MiB/s |

To reproduce locally:

```bash
python -m bench.run --fast
cargo bench -p fastliteral-core --bench parse_bench
```

## Compatibility

The reference behavior is CPython's `Lib/ast.py` rather than the narrative documentation.

| Guarantee | Scope | Status |
|---|---|---|
| Exact value and type | Recursive equality (`bool` vs `int`, `-0.0` vs `+0.0`, dict order, lone surrogates, complex signs) | Guaranteed |
| Exact exception class | `SyntaxError`, `IndentationError`, `ValueError`, `TypeError`, `OverflowError`, `UnicodeEncodeError` | Guaranteed |
| Escape warnings | `SyntaxWarning` on Python 3.12+ (`DeprecationWarning` on 3.11), including promotion under `-Werror` | Guaranteed |
| Error text and position | `SyntaxError.msg`, `lineno`, and `offset` | Best effort |

Verified edge cases in [`tests/test_cases.py`](tests/test_cases.py) and [`tests/test_differential.py`](tests/test_differential.py):

- Integers and limits: inline `i64`/`u64` fast paths, arbitrary-precision ints, dynamic `sys.get_int_max_str_digits()` checks on decimal literals >= 640 digits (while exempting hex/oct/bin and all-zero literals such as `"0" * 4301`), underscore validation (`1_000`, `0x_f`, rejecting `1__0` and `1._0`), leading-zero syntax checks, and bit-exact IEEE 754 float parsing via Rust's `str::parse::<f64>()`.
- Complex and unary operators: `-(1)`, `(-1)+(2j)`, `-0j`, and `-0.0-0j` (adapting to CPython 3.14's `(-0-0j)` vs `(-0+0j)` on 3.11–3.13), rejecting `--5`, `-True`, `2j+1`, `1+(-2j)`, `-(1+2j)`, and `+(-1)` with `ValueError`, and propagating `OverflowError` on `10**400 + 1j`.
- Strings and bytes: all prefixes (`r`, `u`, `b`, `rb`, `br`, case-insensitive), single and triple quotes with `\r\n` to `\n` normalization, implicit concatenation (`'a' 'b'` valid, `'a' b'b'` `SyntaxError`), `\N{...}` Unicode names, octal escapes (`\377` vs `\400` warning), lone UTF-16 surrogates (`"\ud800"`), and invalid escape warnings (`'\d'`, `b'\xff\N{DASH}'`).
- Containers and evaluation order: `set()`, `set ( )`, `(set)()`, `((set))()`, trailing commas, unparenthesized tuples (`1, 2`), `{1: 'a', True: 'b'}`, `{1, True}`, and `TypeError` on unhashable keys or elements.
- Two-phase error precedence: because CPython parses the full expression before evaluating literals, inputs like `[1, --5, 2+]` or `{[1]: 2, 1+}` raise `SyntaxError`, whereas `{[1]: 2, x: 3}` raises `TypeError` and `{x: 3, [1]: 2}` raises `ValueError`.
- Nesting depth: enforces CPython's 200-level nesting limit across `(`, `[`, and `{`.

### Security

Like `ast.literal_eval`, `fastliteral` does not execute arbitrary code and cannot overflow the C stack (the parser is iterative and enforces a 200-level nesting cap). However, a small literal can still allocate large containers in memory, so enforce your own input length limit before passing untrusted input.

## Design

```text
&str -> Lexer (bytes, NUL check, 200-depth limit)
     -> Iterative Parser (<B: Builder>, zero recursion)
          |- PyBuilder   (src/lib.rs, pyo3::ffi)
          '- RustBuilder (crates/fastliteral-core, tests & cargo-fuzz)
```

`crates/fastliteral-core` has no dependency on `pyo3`. Parsing is parameterized over a `Builder` trait so the compiler monomorphizes both `PyBuilder` and `RustBuilder` without dynamic dispatch, allowing `cargo test`, Criterion benchmarks, and `cargo-fuzz` to exercise the exact same parser outside Python.

The parser runs an explicit heap-allocated frame stack (`Paren`, `List`, `BraceFirst`, `DictKey`, `DictValue`, `Set`) rather than recursive Rust calls, avoiding stack overflow even in unoptimized debug builds or long unary sign chains (`"-" * 50_000`). Unescaped strings and bytes borrow directly from the input slice into `PyUnicode_FromStringAndSize` / `PyBytes_FromStringAndSize`, integers up to 19 digits accumulate inline without heap allocation, and big integers format into a 256-byte stack buffer before falling back to `Vec<u8>`.

To keep the wheel small (~258 KiB on Linux x86_64) and match the host interpreter, `sys.get_int_max_str_digits()` is queried only when a decimal integer has >= 640 digits, and `\N{...}` names delegate lazily to `unicodedata.lookup`. When a `ValueError` or `TypeError` occurs mid-parse, the parser switches to a zero-allocation `DiscardBuilder` wrapper to keep checking syntax, digit limits, and warnings through EOF. The extension module uses `#[pymodule(gil_used = false)]` with `PyOnceLock` caches for free-threaded CPython compatibility.

## Development

With Nix (`flake.nix` includes Rust, `maturin`, Python 3.11–3.14, `pytest`, `hypothesis`, `pyperf`, `ruff`, `ty`, and `twine`):

```bash
nix develop
maturin develop --release
pytest -v
```

Test on Python 3.14:

```bash
nix develop .#py314 --command sh -c "maturin develop --release && pytest -v"
```

Or with `uv`:

```bash
uv sync --group dev --group lint --group bench
uv run maturin develop --release
uv run pytest -v
```

Quality checks, fuzzing, and distribution build:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
ruff check . && ruff format --check . && ty check
maturin build --release --out dist && maturin sdist --out dist && twine check dist/*
```

```bash
cd fuzz
cargo +nightly fuzz run parse_arbitrary
```

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Some test vectors in [`tests/test_cases.py`](tests/test_cases.py) are adapted from CPython's `Lib/test/test_ast` under the Python Software Foundation License Version 2.
