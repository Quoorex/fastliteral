"""Type-strict recursive equality helper for differential tests."""

from __future__ import annotations

import math
import struct


def strict_equal(a: object, b: object) -> bool:
    """Compare two Python objects recursively with exact type and float bit parity.

    Standard ``==`` treats ``1 == True``, ``0.0 == -0.0``, and differently ordered
    dicts as equal. ``strict_equal`` requires identical runtime types, IEEE 754 bit
    patterns for floats/complex parts, and identical insertion order for dicts.
    """
    if type(a) is not type(b):
        return False

    if isinstance(a, float) and isinstance(b, float):
        if math.isnan(a) and math.isnan(b):
            return True
        return struct.pack("!d", a) == struct.pack("!d", b)

    if isinstance(a, complex) and isinstance(b, complex):
        return strict_equal(a.real, b.real) and strict_equal(a.imag, b.imag)

    if isinstance(a, list) and isinstance(b, list):
        return len(a) == len(b) and all(strict_equal(x, y) for x, y in zip(a, b, strict=True))

    if isinstance(a, tuple) and isinstance(b, tuple):
        return len(a) == len(b) and all(strict_equal(x, y) for x, y in zip(a, b, strict=True))

    if isinstance(a, dict) and isinstance(b, dict):
        return len(a) == len(b) and all(
            strict_equal(ka, kb) and strict_equal(va, vb)
            for (ka, va), (kb, vb) in zip(a.items(), b.items(), strict=True)
        )

    if isinstance(a, set) and isinstance(b, set):
        if len(a) != len(b):
            return False
        remaining = list(b)
        for item_a in a:
            for idx, item_b in enumerate(remaining):
                if strict_equal(item_a, item_b):
                    remaining.pop(idx)
                    break
            else:
                return False
        return True

    return a == b
