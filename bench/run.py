"""Reproducible benchmark runner comparing ``fastliteral`` against CPython parsers.

Usage:
    python -m bench.run --fast               # Multi-process pyperf benchmark (fast mode)
    python -m bench.run                      # Full multi-process pyperf benchmark
    python -m bench.run --quick              # Single-process quick timing + memory report
    python -m bench.run --fast --json out.json
"""

from __future__ import annotations

import argparse
import ast
import json
import os
import pickle
import platform
import statistics
import sys
import time
import tracemalloc
from pathlib import Path
from typing import Any

import fastliteral

_REPO_ROOT = str(Path(__file__).resolve().parent.parent)
if _REPO_ROOT not in sys.path:
    sys.path.insert(0, _REPO_ROOT)

from bench.datasets import Dataset, build_datasets  # noqa: E402


def _eval_items_fastliteral(items: list[str]) -> int:
    count = 0
    fn = fastliteral.literal_eval
    for item in items:
        fn(item)
        count += 1
    return count


def _eval_items_ast(items: list[str]) -> int:
    count = 0
    fn = ast.literal_eval
    for item in items:
        fn(item)
        count += 1
    return count


def _eval_items_builtin_eval(items: list[str]) -> int:
    count = 0
    fn = eval
    empty_ns: dict[str, Any] = {}
    for item in items:
        fn(item, empty_ns, empty_ns)
        count += 1
    return count


def _measure_quick(fn: Any, args: tuple[Any, ...], loops: int, repeats: int = 15) -> float:
    for _ in range(3):
        fn(*args)
    samples = []
    for _ in range(repeats):
        t0 = time.perf_counter()
        for _ in range(loops):
            fn(*args)
        t1 = time.perf_counter()
        samples.append((t1 - t0) / loops)
    return statistics.median(samples)


def _measure_peak_memory(fn: Any, args: tuple[Any, ...]) -> int:
    tracemalloc.start()
    tracemalloc.reset_peak()
    fn(*args)
    _, peak = tracemalloc.get_traced_memory()
    tracemalloc.stop()
    return peak


def _fmt_time(seconds: float) -> str:
    if seconds < 1e-3:
        return f"{seconds * 1e6:.1f} us"
    return f"{seconds * 1e3:.3f} ms"


def _fmt_mem(num_bytes: int) -> str:
    if num_bytes >= 1024 * 1024:
        return f"{num_bytes / (1024 * 1024):.2f} MiB"
    return f"{num_bytes / 1024:.1f} KiB"


def _meta() -> dict[str, Any]:
    return {
        "python": platform.python_version(),
        "implementation": platform.python_implementation(),
        "os": f"{platform.system()} {platform.release()} ({platform.machine()})",
        "cpu_count": os.cpu_count(),
        "fastliteral_version": fastliteral.__version__,
    }


def _print_and_save(
    datasets: dict[str, Dataset],
    timings: dict[str, dict[str, float | None]],
    json_path: Path | None,
) -> None:
    meta = _meta()
    results: dict[str, Any] = {"meta": meta, "datasets": {}}

    print(f"\nPython {meta['python']} | {meta['os']} | CPUs: {meta['cpu_count']}\n")
    print(
        "| Dataset | Payload | `ast.literal_eval` | `fastliteral` | Speedup | "
        "`eval` | `json.loads` | `pickle.loads` | PyMem Peak (`ast` -> `fastliteral`) |"
    )
    print("|---|---:|---:|---:|---:|---:|---:|---:|---:|")

    for name, ds in datasets.items():
        t = timings[name]
        ast_s = t["ast_s"] or 0.0
        fast_s = t["fast_s"] or 0.0
        eval_s = t["eval_s"] or 0.0
        json_s = t.get("json_s")
        pickle_s = t.get("pickle_s")

        ast_mem = _measure_peak_memory(_eval_items_ast, (ds.items,))
        fast_mem = _measure_peak_memory(_eval_items_fastliteral, (ds.items,))
        speedup = ast_s / fast_s if fast_s > 0 else 0.0

        results["datasets"][name] = {
            "bytes": ds.total_bytes,
            "description": ds.description,
            "ast_s": ast_s,
            "fast_s": fast_s,
            "speedup": speedup,
            "eval_s": eval_s,
            "json_s": json_s,
            "pickle_s": pickle_s,
            "ast_mem": ast_mem,
            "fast_mem": fast_mem,
        }

        json_str = _fmt_time(json_s) if json_s is not None else "n/a"
        pickle_str = _fmt_time(pickle_s) if pickle_s is not None else "n/a"
        mem_str = f"{_fmt_mem(ast_mem)} -> {_fmt_mem(fast_mem)}"

        print(
            f"| `{name}` | {ds.total_bytes / 1024:.1f} KiB | "
            f"{_fmt_time(ast_s)} | **{_fmt_time(fast_s)}** | **{speedup:.1f}x** | "
            f"{_fmt_time(eval_s)} | {json_str} | {pickle_str} | {mem_str} |"
        )

    if json_path is not None:
        json_path.write_text(json.dumps(results, indent=2), encoding="utf-8")
        print(f"\nSaved JSON report to {json_path}")


def run_quick(json_path: Path | None) -> None:
    datasets = build_datasets()
    timings: dict[str, dict[str, float | None]] = {}
    for name, ds in datasets.items():
        loops = 20 if name == "small" else 40
        timings[name] = {
            "ast_s": _measure_quick(_eval_items_ast, (ds.items,), loops=loops),
            "fast_s": _measure_quick(_eval_items_fastliteral, (ds.items,), loops=loops),
            "eval_s": _measure_quick(_eval_items_builtin_eval, (ds.items,), loops=loops),
            "json_s": (
                _measure_quick(json.loads, (ds.json_payload,), loops=loops)
                if ds.json_payload is not None
                else None
            ),
            "pickle_s": (
                _measure_quick(pickle.loads, (ds.pickle_payload,), loops=loops)
                if ds.pickle_payload is not None
                else None
            ),
        }
    _print_and_save(datasets, timings, json_path)


def run_pyperf() -> None:
    import pyperf

    def add_cmdline_args(cmd: list[str], args: argparse.Namespace) -> None:
        if args.json is not None:
            cmd.extend(["--json", str(args.json)])

    runner = pyperf.Runner(add_cmdline_args=add_cmdline_args)
    runner.argparser.add_argument(
        "--json",
        type=Path,
        default=None,
        help="Optional output path for structured JSON benchmark results.",
    )
    args = runner.parse_args()
    datasets = build_datasets()
    timings: dict[str, dict[str, float | None]] = {}

    for name, ds in datasets.items():
        b_ast = runner.bench_func(f"{name}:ast", _eval_items_ast, ds.items)
        b_fast = runner.bench_func(f"{name}:fastliteral", _eval_items_fastliteral, ds.items)
        b_eval = runner.bench_func(f"{name}:eval", _eval_items_builtin_eval, ds.items)
        b_json = (
            runner.bench_func(f"{name}:json", json.loads, ds.json_payload)
            if ds.json_payload is not None
            else None
        )
        b_pickle = (
            runner.bench_func(f"{name}:pickle", pickle.loads, ds.pickle_payload)
            if ds.pickle_payload is not None
            else None
        )
        if not args.worker:
            timings[name] = {
                "ast_s": float(b_ast.median()) if b_ast is not None else 0.0,
                "fast_s": float(b_fast.median()) if b_fast is not None else 0.0,
                "eval_s": float(b_eval.median()) if b_eval is not None else 0.0,
                "json_s": float(b_json.median()) if b_json is not None else None,
                "pickle_s": float(b_pickle.median()) if b_pickle is not None else None,
            }

    if not args.worker:
        _print_and_save(datasets, timings, args.json)


def main(argv: list[str] | None = None) -> None:
    raw_argv = sys.argv[1:] if argv is None else argv
    if "--quick" in raw_argv:
        parser = argparse.ArgumentParser(description="Quick fastliteral benchmark.")
        parser.add_argument("--quick", action="store_true")
        parser.add_argument("--json", type=Path, default=None)
        args = parser.parse_args(raw_argv)
        run_quick(args.json)
    else:
        run_pyperf()


if __name__ == "__main__":
    main()
