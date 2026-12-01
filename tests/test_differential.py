"""Differential and mutation fuzz tests using Hypothesis with ``ast.literal_eval`` as oracle."""

from __future__ import annotations

import ast
import warnings

import fastliteral
from hypothesis import given, settings
from hypothesis import strategies as st

from tests.strict_equal import strict_equal


def assert_same_outcome(src: str) -> None:
    """Assert identical value/type or identical exception class against ``ast.literal_eval``."""
    with warnings.catch_warnings(record=True) as exp_w:
        warnings.simplefilter("always")
        try:
            exp_val = ast.literal_eval(src)
            exp_exc: Exception | None = None
        except Exception as exc:
            exp_val = None
            exp_exc = exc

    with warnings.catch_warnings(record=True) as got_w:
        warnings.simplefilter("always")
        try:
            got_val = fastliteral.literal_eval(src)
            got_exc: Exception | None = None
        except Exception as exc:
            got_val = None
            got_exc = exc

    if exp_exc is not None:
        assert got_exc is not None, (
            f"expected {type(exp_exc).__name__}({exp_exc}) for {src!r}, got {got_val!r}"
        )
        assert type(got_exc) is type(exp_exc), (
            f"exception mismatch for {src!r}: got {type(got_exc).__name__}({got_exc}) "
            f"vs {type(exp_exc).__name__}({exp_exc})"
        )
    else:
        assert got_exc is None, f"unexpected error for {src!r}: {type(got_exc).__name__}: {got_exc}"
        assert strict_equal(got_val, exp_val), f"mismatch for {src!r}: {got_val!r} != {exp_val!r}"
        assert [w.category for w in got_w] == [w.category for w in exp_w]


hashable_scalars = st.one_of(
    st.none(),
    st.booleans(),
    st.integers(min_value=-(10**30), max_value=10**30),
    st.floats(allow_nan=True, allow_infinity=True),
    st.complex_numbers(allow_nan=True, allow_infinity=True),
    st.text(max_size=25),
    st.binary(max_size=25),
    st.just(...),
)

any_python_literals = st.recursive(
    hashable_scalars,
    lambda children: st.one_of(
        st.lists(children, max_size=6),
        st.lists(children, max_size=6).map(tuple),
        st.sets(hashable_scalars, max_size=6),
        st.dictionaries(hashable_scalars, children, max_size=6),
    ),
    max_leaves=24,
)


@given(obj=any_python_literals)
@settings(max_examples=400, deadline=None)
def test_roundtrip_random_objects(obj: object) -> None:
    assert_same_outcome(repr(obj))


_ATOM_TOKENS = [
    "0",
    "00",
    "01",
    "1_000",
    "1__0",
    "0x_f",
    "0o17",
    "0b_101",
    ".5",
    "5.",
    "1e5",
    "1e-999",
    "1e999",
    "-0.0",
    "0j",
    "-0j",
    "2j",
    "True",
    "False",
    "None",
    "...",
    "set()",
    "(set)()",
    "set(1)",
    "'abc'",
    '"xyz"',
    "u'u'",
    "r'\\d'",
    r"'\d'",
    r"'\N{EM DASH}'",
    "b'bytes'",
    r"b'\xff'",
    "f'x'",
    "foo",
    "[1]",
]


@st.composite
def grammar_expressions(draw: st.DrawFn) -> str:
    depth = draw(st.integers(min_value=0, max_value=3))
    if depth == 0:
        sign = draw(st.sampled_from(["", "+", "-", "--", "+-"]))
        atom = draw(st.sampled_from(_ATOM_TOKENS))
        ws = draw(st.sampled_from(["", " ", "\t", " \\\n "]))
        comment = draw(st.sampled_from(["", " # c"]))
        return f"{ws}{sign}{atom}{comment}"

    kind = draw(st.sampled_from(["binop", "list", "tuple", "dict", "set", "paren", "concat"]))
    if kind == "binop":
        lhs = draw(st.sampled_from(["1", "-1", "(1)", "(-1)", "1.5", "2j", "True"]))
        op = draw(st.sampled_from(["+", "-", " + ", " - ", "*"]))
        rhs = draw(st.sampled_from(["2j", "-2j", "(2j)", "1", "3.0"]))
        return f"{lhs}{op}{rhs}"
    if kind == "list":
        items = draw(st.lists(st.sampled_from(_ATOM_TOKENS), min_size=0, max_size=4))
        trail = draw(st.sampled_from(["", ","]))
        return "[" + ", ".join(items) + (trail if items else "") + "]"
    if kind == "tuple":
        items = draw(st.lists(st.sampled_from(_ATOM_TOKENS), min_size=0, max_size=4))
        trail = "," if len(items) == 1 else draw(st.sampled_from(["", ","]))
        return "(" + ", ".join(items) + (trail if items else "") + ")"
    if kind == "dict":
        pairs = draw(
            st.lists(
                st.tuples(st.sampled_from(_ATOM_TOKENS), st.sampled_from(_ATOM_TOKENS)),
                min_size=0,
                max_size=4,
            )
        )
        star = draw(st.sampled_from(["", ", **{1: 2}"]))
        body = ", ".join(f"{k}: {v}" for k, v in pairs)
        return "{" + body + (star if pairs else "") + "}"
    if kind == "set":
        items = draw(st.lists(st.sampled_from(_ATOM_TOKENS), min_size=1, max_size=4))
        return "{" + ", ".join(items) + "}"
    if kind == "paren":
        inner = draw(st.sampled_from(_ATOM_TOKENS))
        prefix = draw(st.sampled_from(["", "-", "+"]))
        return f"{prefix}({inner})"
    # Implicit string/bytes concatenation
    s1 = draw(st.sampled_from(["'a'", '"b"', "r'\\n'", "b'x'", "rb'y'", "u'z'"]))
    s2 = draw(st.sampled_from(["'c'", "b'd'", "r'e'", "f'g'"]))
    sep = draw(st.sampled_from([" ", "\t", " \\\n "]))
    return f"{s1}{sep}{s2}"


@given(src=grammar_expressions())
@settings(max_examples=500, deadline=None)
def test_grammar_based_expressions(src: str) -> None:
    assert_same_outcome(src)


_MUTATION_CORPUS = [
    "{'a': [1, 2.5, -3+4j, True, None, ...], 's': ('x' 'y', b'\\xff'), 't': set()}",
    'r"""hello\\nworld"""',
    "1_000_000 + 2.5e-3j",
    "(set)()",
    "{1: 'a', True: 'b', 0: -0.0}",
]
_MUTATION_ALPHABET = list("()[]{}:,'\"\n\r\t\\+-*/.0123456789abcdefjrxbuNTFe_# \x0c")


@given(
    seed=st.sampled_from(_MUTATION_CORPUS),
    ops=st.lists(
        st.tuples(
            st.sampled_from(["insert", "delete", "replace"]),
            st.integers(min_value=0, max_value=120),
            st.sampled_from(_MUTATION_ALPHABET),
        ),
        min_size=1,
        max_size=4,
    ),
)
@settings(max_examples=500, deadline=None)
def test_byte_mutations_against_oracle(
    seed: str,
    ops: list[tuple[str, int, str]],
) -> None:
    buf = list(seed)
    for op, raw_idx, ch in ops:
        if not buf:
            buf.append(ch)
            continue
        idx = raw_idx % len(buf)
        if op == "insert":
            buf.insert(idx, ch)
        elif op == "delete":
            buf.pop(idx)
        else:
            buf[idx] = ch
    assert_same_outcome("".join(buf))
