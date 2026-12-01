"""Deterministic benchmark dataset generators for ``fastliteral``."""

from __future__ import annotations

import json
import pickle
import random
from dataclasses import dataclass


@dataclass(frozen=True)
class Dataset:
    """A benchmark workload consisting of one or more literal strings."""

    name: str
    description: str
    items: list[str]
    total_bytes: int
    json_payload: str | None = None
    pickle_payload: bytes | None = None


def _make_small(rng: random.Random) -> Dataset:
    samples = [
        "(1, 'hello', True)",
        "{'id': 42, 'ok': None}",
        "[10, 20, 30, 40]",
        "('layer', (None, 512), 0.001)",
        "{1, 2, 3, 4}",
        "1_000_000",
        "'plain_ascii_token'",
        "b'header_v1'",
    ]
    items = [samples[rng.randrange(len(samples))] for _ in range(500)]
    return Dataset(
        name="small",
        description="500 short literals (per-call overhead)",
        items=items,
        total_bytes=sum(len(s) for s in items),
    )


def _make_nested(rng: random.Random) -> Dataset:
    records = []
    for i in range(180):
        records.append(
            {
                "id": i,
                "name": f"node_{i:04d}",
                "active": (i % 2 == 0),
                "weight": round(rng.uniform(-10.0, 10.0), 6),
                "bias": None if i % 7 == 0 else round(rng.uniform(-1.0, 1.0), 4),
                "dims": [64, 128, 256, i % 16],
                "meta": {
                    "epoch": i // 10,
                    "tags": ["train", "fp16", f"shard_{i % 4}"],
                    "nested": {"ok": True, "score": i * 0.125},
                },
            }
        )
    lit = repr(records)
    return Dataset(
        name="nested",
        description="~42 KB nested dicts/lists/numbers/strings (JSON-comparable)",
        items=[lit],
        total_bytes=len(lit),
        json_payload=json.dumps(records),
        pickle_payload=pickle.dumps(records),
    )


def _make_strings(rng: random.Random) -> Dataset:
    chunks = []
    for i in range(400):
        if i % 3 == 0:
            chunks.append(f"plain_identifier_payload_{i}_" + "abcdefghij" * 4)
        elif i % 3 == 1:
            chunks.append(f'line_{i}\n\tvalue=\\test\\path_{rng.randint(100, 999)}"quoted"')
        else:
            chunks.append(f"unicode_token_{i}_αβγ_€_\U00010437_{rng.randint(1, 999)}")
    lit = repr(chunks)
    return Dataset(
        name="strings",
        description="~36 KB list of plain, escaped, and Unicode strings",
        items=[lit],
        total_bytes=len(lit),
    )


def _make_numbers(rng: random.Random) -> Dataset:
    nums: list[str] = []
    for i in range(600):
        kind = i % 5
        if kind == 0:
            nums.append(str(rng.randint(-1_000_000, 1_000_000)))
        elif kind == 1:
            nums.append(f"{rng.uniform(-1e4, 1e4):.8g}")
        elif kind == 2:
            nums.append(f"{rng.randint(1, 999)}.{rng.randint(0, 999)}e-{rng.randint(1, 9)}")
        elif kind == 3:
            nums.append(f"({rng.randint(-50, 50)}{rng.choice(['+', '-'])}{rng.randint(1, 50)}j)")
        else:
            nums.append(str(10**35 + rng.randint(0, 10**12)))
    lit = "[" + ", ".join(nums) + "]"
    return Dataset(
        name="numbers",
        description="~16 KB ints, big ints, floats, scientific, complex",
        items=[lit],
        total_bytes=len(lit),
    )


def _make_real(rng: random.Random) -> Dataset:
    # Realistic RETURNN-style neural network config + training log payload
    # featuring tuples, sets, bytes, Ellipsis, None, floats, and large step IDs.
    layers = {}
    for idx in range(90):
        layers[f"enc_{idx:02d}_ffn"] = {
            "class": "linear",
            "from": [f"enc_{idx - 1:02d}_attn"] if idx > 0 else ["data:source"],
            "n_out": 512 if idx % 2 == 0 else 2048,
            "activation": "swish" if idx % 3 else None,
            "dropout": round(0.05 * (idx % 4), 2),
            "shape_hint": (None, 1024, 512),
            "flags": {"fp16", "grad_ckpt", f"stage_{idx % 3}"},
            "seed_bytes": bytes([idx & 0xFF, 0x42, 0x7F, (idx * 7) & 0xFF]),
            "step_id": 10_000_000_000 + idx * 12345,
            "lr_schedule": (0.0001, 0.001, 0.985),
            "eps": 1e-6,
            "active": True,
            "loss_scale": rng.uniform(0.5, 2.0),
        }
    lit = repr(layers)
    return Dataset(
        name="real",
        description="~37 KB RETURNN-style ML config/log (tuples, sets, bytes, ...)",
        items=[lit],
        total_bytes=len(lit),
        pickle_payload=pickle.dumps(layers),
    )


def build_datasets(seed: int = 42) -> dict[str, Dataset]:
    """Generate all reproducible benchmark datasets using a fixed PRNG seed."""
    rng = random.Random(seed)
    builders = (_make_small, _make_nested, _make_strings, _make_numbers, _make_real)
    return {ds.name: ds for ds in (fn(rng) for fn in builders)}
