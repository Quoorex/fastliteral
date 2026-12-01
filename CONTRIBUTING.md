# Contributing

## Development setup

The repository provides a `flake.nix` dev shell with Rust, `maturin`, Python
3.11–3.14, `pytest`, `hypothesis`, `pyperf`, `ruff`, `ty`, and `twine`:

```bash
nix develop
maturin develop --release
pytest -v
```

To run the suite on another Python version:

```bash
nix develop .#py314 --command sh -c "maturin develop --release && pytest -v"
```

Alternatively, using `uv` and a local Rust toolchain:

```bash
uv sync --group dev --group lint --group bench
uv run maturin develop --release
uv run pytest -v
```

## Checks

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
ruff check .
ruff format --check .
ty check
pytest -v
```

`crates/fastliteral-core` must stay free of any `pyo3` dependency so it can be
tested, benchmarked, and fuzzed without a Python interpreter. Compatibility fixes
against `ast.literal_eval` should include a test case in `tests/test_cases.py`
or `tests/test_differential.py`.
