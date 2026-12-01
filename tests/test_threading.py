"""Concurrency tests verifying thread-safe execution (free-threading ready)."""

from __future__ import annotations

import ast
from concurrent.futures import ThreadPoolExecutor

import fastliteral

from tests.strict_equal import strict_equal


def test_concurrent_literal_eval() -> None:
    samples = [
        "{'k': [1, 2.5, -3+4j, True, False, None, ...], 's': set()}",
        r"'\N{EM DASH}' '—'",
        "123456789012345678901234567890 + 0.5j",
        "[('a', i) for i in ()]",
        r"b'\xff' b'\x00'",
        "0xdead_beef",
    ]

    def worker(idx: int) -> None:
        src = samples[idx % len(samples)]
        for _ in range(100):
            if idx % len(samples) == 3:
                try:
                    fastliteral.literal_eval(src)
                except ValueError:
                    pass
                else:
                    raise AssertionError("expected ValueError")
            else:
                got = fastliteral.literal_eval(src)
                exp = ast.literal_eval(src)
                assert strict_equal(got, exp)

    with ThreadPoolExecutor(max_workers=8) as pool:
        list(pool.map(worker, range(32)))
