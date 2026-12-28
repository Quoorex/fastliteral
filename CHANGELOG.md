# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - 2026-12-29

### Added

- Prebuilt wheels for Python 3.15 and free-threaded 3.15t.

### Changed

- Upgraded PyO3 to 0.30, which officially supports Python 3.15.
- Long strings and strings with escapes parse faster.
- Dicts with the same ASCII string keys share the key objects, which reduces parse time and memory use.

### Fixed

- `\N{...}` with a Unicode named sequence (e.g. `KEYCAP NUMBER SIGN`) raises `SyntaxError` instead of returning only its first character.
- A line continuation at the end of input raises `SyntaxError`.
- Form feeds and line continuations in leading whitespace are treated like CPython when checking indentation.
- Invalid escape sequences warn once per string literal, are no longer reported twice when parsing falls back to `ast.literal_eval`, and are attributed to `<unknown>` and the source line instead of the caller.
- A backslash before a non-ASCII character no longer warns, or fails when warnings are errors.

## [0.1.1] - 2026-12-01

### Changed

- Shortened the README to focus on installation, usage, compatibility, and benchmarks.
- Fixed CI and wheel publishing workflows for Linux (manylinux/musllinux), macOS (Apple Silicon and Intel), Windows, and free-threaded Python.

## [0.1.0] - 2026-12-01

### Added

- `fastliteral-core` crate: single-pass lexer and iterative heap-stack parser decoupled from Python via a monomorphized `Builder` trait, plus `RustBuilder` for standalone tests, Criterion benchmarks, and `cargo-fuzz`.
- `fastliteral.literal_eval(node_or_string, /)` PyO3 extension constructing Python objects directly via `pyo3::ffi`, with `ast.literal_eval` passthrough for `ast.AST` nodes and non-`str` inputs.
- Compatibility with CPython 3.11–3.15 literal semantics: numeric prefixes and underscore checks, `sys.get_int_max_str_digits()` enforcement, `\N{...}` Unicode name lookups, lone surrogates, `SyntaxWarning`/`DeprecationWarning` emission, `IndentationError`/`SyntaxError` positions, two-phase `SyntaxError`-before-`ValueError` precedence, and CPython's 200-level nesting limit.
- Free-threading support (`gil_used = false`), `.pyi` type stubs, and `py.typed` marker.
- Differential/mutation Hypothesis test suite and `pyperf` benchmark suite.
