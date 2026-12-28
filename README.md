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

`fastliteral` is a drop-in replacement for Python's `ast.literal_eval`, written in Rust. It parses Python literals and builds Python objects in a single pass, making it 9.5x to 22.8x faster on Python literal data that cannot use JSON (tuples, sets, `bytes`, large integers, complex numbers, `repr()` dumps).

## Install

```bash
pip install fastliteral
```

Or with `uv`:

```bash
uv add fastliteral
```

Requires Python 3.11+ (tested on CPython 3.11–3.15, including free-threaded 3.14t and 3.15t).

## Usage

```python
from fastliteral import literal_eval

data = literal_eval("{'layers': (None, 512), 'tags': {'fp16', 'encoder'}, 'blob': b'\\x00\\xff'}")
# {'layers': (None, 512), 'tags': {'fp16', 'encoder'}, 'blob': b'\x00\xff'}
```

`literal_eval(node_or_string, /)` matches the `ast.literal_eval` signature. Pre-parsed `ast.AST` nodes and non-`str` inputs fall back to `ast.literal_eval`. Type stubs ([`__init__.pyi`](python/fastliteral/__init__.pyi)) and [`py.typed`](python/fastliteral/py.typed) are included.

## Benchmarks

Measured with [`pyperf`](https://pyperf.readthedocs.io/) (`python -m bench.run --fast`) and `tracemalloc` on Python 3.13.18, Linux 7.3.10 (`x86_64`), AMD Ryzen 7 7840HS:

| Dataset | Payload | `ast.literal_eval` | `fastliteral` | Speedup | `eval` | `json.loads` | `pickle.loads` | PyMem Peak (`ast` -> `fastliteral`) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| [`small`](bench/datasets.py) | 8.7 KiB | 2.809 ms | **126.1 us** | **22.3x** | 2.937 ms | n/a | n/a | 249.0 KiB -> **0.3 KiB** |
| [`nested`](bench/datasets.py) | 37.6 KiB | 8.954 ms | **392.3 us** | **22.8x** | 6.274 ms | 276.1 us | 124.4 us | 5.97 MiB -> **183.9 KiB** |
| [`strings`](bench/datasets.py) | 19.7 KiB | 480.3 us | **50.3 us** | **9.5x** | 386.7 us | n/a | n/a | 487.2 KiB -> **50.4 KiB** |
| [`numbers`](bench/datasets.py) | 9.3 KiB | 1.213 ms | **67.2 us** | **18.0x** | 851.1 us | n/a | n/a | 915.0 KiB -> **20.2 KiB** |
| [`real`](bench/datasets.py) | 30.3 KiB | 4.264 ms | **262.1 us** | **16.3x** | 3.829 ms | n/a | 74.2 us | 3.52 MiB -> **121.9 KiB** |

## Compatibility

| Guarantee | Scope | Status |
|---|---|---|
| Exact value and type | Recursive equality (`bool` vs `int`, `-0.0` vs `+0.0`, dict order, lone surrogates, complex signs) | Guaranteed |
| Exact exception class | `SyntaxError`, `IndentationError`, `ValueError`, `TypeError`, `OverflowError`, `UnicodeEncodeError` | Guaranteed |
| Escape warnings | `SyntaxWarning` on Python 3.12+ (`DeprecationWarning` on 3.11), including promotion under `-Werror` | Guaranteed |
| Error text and position | `SyntaxError.msg`, `lineno`, and `offset` | Best effort |

`fastliteral` follows CPython's `Lib/ast.py` semantics, including `sys.get_int_max_str_digits()`, `\N{...}` Unicode names, implicit string concatenation, comments, line continuations, CPython's 200-level nesting guard, and CPython 3.11–3.15 differences. Parity is verified via differential and mutation fuzzing in [`tests/`](tests/).

Like `ast.literal_eval`, `fastliteral` does not execute arbitrary code and enforces CPython's 200-level nesting cap, but small inputs can still allocate large containers. Enforce your own input size limit when parsing untrusted data.

## Contributing & License

See [CONTRIBUTING.md](CONTRIBUTING.md) for local setup (`nix develop` or `uv`), tests, and benchmarks.

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option. Some test vectors in [`tests/test_cases.py`](tests/test_cases.py) are adapted from CPython's `Lib/test/test_ast` under the Python Software Foundation License Version 2.
