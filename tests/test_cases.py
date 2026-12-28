# Some test vectors in `CPYTHON_LITERAL_EVAL_VECTORS` are adapted from CPython's
# `Lib/test/test_ast/test_ast.py` (Python Software Foundation License Version 2).
"""Deterministic edge-case and compatibility test suite for ``fastliteral``."""

from __future__ import annotations

import ast
import contextlib
import sys
import warnings
from typing import Any

import fastliteral
import pytest

from tests.strict_equal import strict_equal


def _eval_both(src: str):
    """Evaluate ``src`` with both ``ast.literal_eval`` and ``fastliteral.literal_eval``."""
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        try:
            expected = ast.literal_eval(src)
            exp_exc: Exception | None = None
        except Exception as exc:
            expected = None
            exp_exc = exc

        try:
            got = fastliteral.literal_eval(src)
            got_exc: Exception | None = None
        except Exception as exc:
            got = None
            got_exc = exc

    return expected, exp_exc, got, got_exc


# Core edge cases plus CPython literal_eval coverage.
EDGE_CASE_VECTORS = [
    "1" * 4301,
    "0x" + "f" * 5000,
    "0" * 4301,
    "-5",
    "--5",
    "-True",
    "+True",
    "1+2j",
    "-1-2j",
    "2j+1",
    "1+2",
    "{1: 'a', True: 'b'}",
    "{True: 'a', 1: 'b'}",
    "{1, True}",
    "{True, 1}",
    "{[1]: 2}",
    "{[1]}",
    "set()",
    "set ( )",
    "(set)()",
    "((set))()",
    "'a' 'b'",
    "'a' b'b'",
    "b'a' 'b'",
    "b'a' b'b'",
    "f'x'",
    "r'\\d'",
    r"'\d'",
    r"b'\xff\N{DASH}'",
    r"'\N{EM DASH}'",
    r"'\N{em dash}'",
    "  1",
    "\t1",
    "\n1",
    "\r1",
    "\r\n1",
    "\x0c1",
    "1 # c",
    "(1,\n 2)",
    "...",
    "(...)",
    "1_000",
    "0o17",
    "0x_f",
    "0b_1",
    "1e999",
    "-1e999",
    "1e999j",
    "-0.0",
    "+0.0",
    "-0j",
    "0-0j",
    "-0.0-0j",
    "-0.0+0j",
    "u'x'",
    "R'\\n'",
    "rb'\\n'",
    "br'\\n'",
    "[1,]",
    "(1)",
    "(1,)",
    "()",
    "(())",
    "1, 2",
    "1,",
    "{**{}}",
    "{1: 2, **{3: 4}}",
    "-(1)",
    "+(1)",
    "+(-1)",
    "(1)+(2j)",
    "(-1)+(2j)",
    "1+(-2j)",
    "-(1+2j)",
    "-(9223372036854775808)",
    "-9223372036854775808",
    "9223372036854775807",
    "18446744073709551615",
    "-18446744073709551615",
    # Named sequences resolve via `unicodedata.lookup` but are not valid in `\N{...}`.
    r"'\N{KEYCAP NUMBER SIGN}'",
    r"'\N{LATIN SMALL LETTER R WITH TILDE}'",
    # Line continuation followed by end of input.
    "1\\\n",
    "1 \\\r\n",
    "\\\n",
    "[1]\\\n",
    "x\\\n",
    "\n \\\n",
    "1 \\\n ",
    # Form feed resets the indentation column.
    "\x0c 1",
    "\x0c\t1",
    " \x0c1",
    "\n \x0c1",
    "\n \x0c 1",
    "\x0c x",
    # Indentation split by a line continuation.
    "\n  \\\n1",
    "\n\\\n 1",
    "\n\\\n \x0c1",
    "\n \\\n\x0c1",
    "2\n  \\\n#c",
]

CPYTHON_LITERAL_EVAL_VECTORS = [
    "None",
    "True",
    "False",
    "[]",
    "[1, 2, 3]",
    "()",
    "(1, 2, 3)",
    "{}",
    "{1: 2, 3: 4}",
    "{1, 2, 3}",
    '"hello"',
    "'world'",
    '"""multi\nline"""',
    "'''multi\r\nline'''",
    "r'''raw\r\nline'''",
    "b'bytes'",
    "6",
    "6.5",
    ".5",
    "5.",
    "5.j",
    ".5j",
    "1e5j",
    "6j",
    "-6j",
    "6+4j",
    "6-4j",
    "-6+4j",
    "-6-4j",
    "4.5+3.2j",
    "+6",
    "+6.5",
    "+6j",
    "6+4.0j",
    "00",
    "00_0",
    "00j",
    "01j",
    "01",
    "0_1",
    "1__0",
    "1._0",
    "1_.0",
    "1e_5",
    "1e5_0",
    "1_j",
    "0b",
    "0x",
    "0o",
    "0b2",
    "0o8",
    "0xg",
    "123abc",
    "1j2",
    "1ja",
    "1e",
    "1e+",
    "1and 2",
    "1else",
    "set(1)",
    "set(*[])",
    "set",
    "(set)",
    "foo",
    "def",
    "lambda: 1",
    "[x for x in ()]",
    "{x for x in ()}",
    "{k: v for k, v in ()}",
    "(x for x in ())",
    "[*[]]",
    "{*{}}",
    "'a'[0]",
    "'a'.upper()",
    "1 .real",
    "1.real",
    "1..real",
    "1.__class__",
    "1; 2",
    "1 = 2",
    "1 * 2",
    "~1",
    "",
    "   ",
    "# only comment",
    "1 \\\n + 2j",
    "1 \\ \n",
    " \\\n 0",
    " \\\n +-0.0",
    "\\\n0",
    "+\\\n 0",
    "\x00",
    '"a\x00b"',
    "\ufeff1",
    "\u00a01",
    "\n  1",
    "1\n  ",
    "1\n  \n",
    r'"\377"',
    r'"\400"',
    r'"\777"',
    r'"\78"',
    r'b"\377"',
    r'b"\400"',
    r'b"\x41"',
    r'"\x4"',
    r'"\u0041"',
    r'"\u123"',
    r'"\U0001f600"',
    r'"\U00110000"',
    r'"\N{NO SUCH NAME}"',
    r'"\N{EM DASH"',
    r'"\N"',
    "b'é'",
    r'r"\"\"\""',
    '""""""',
    '"""a""""',
    '"""a\\""""',
    "1" * 400 + "+1j",
    "0x" + "f" * 400 + "+1j",
]


@pytest.mark.parametrize("src", EDGE_CASE_VECTORS + CPYTHON_LITERAL_EVAL_VECTORS)
def test_oracle_parity_cases(src: str) -> None:
    expected, exp_exc, got, got_exc = _eval_both(src)
    if exp_exc is not None:
        assert got_exc is not None, f"expected {type(exp_exc).__name__} for {src!r}, got {got!r}"
        assert type(got_exc) is type(exp_exc), (
            f"exception mismatch for {src!r}: got {type(got_exc).__name__}({got_exc}) "
            f"vs {type(exp_exc).__name__}({exp_exc})"
        )
    else:
        assert got_exc is None, f"unexpected error for {src!r}: {type(got_exc).__name__}: {got_exc}"
        assert strict_equal(got, expected), f"value mismatch for {src!r}: {got!r} != {expected!r}"


@pytest.mark.parametrize("left,right", [("(", ")"), ("[", "]"), ("{", "}")])
@pytest.mark.parametrize("depth", [199, 200, 201, 1000])
def test_nesting_depth_limit(left: str, right: str, depth: int) -> None:
    prefix = '{"a":' if left == "{" else left
    src = prefix * depth + "1" + right * depth
    expected, exp_exc, got, got_exc = _eval_both(src)
    if exp_exc is not None:
        assert type(got_exc) is type(exp_exc)
    else:
        assert got_exc is None
        assert strict_equal(got, expected)


def test_escape_warnings_match_cpython() -> None:
    expected_cat = SyntaxWarning if sys.version_info >= (3, 12) else DeprecationWarning

    for src in [r"'\d'", r"b'\xff\N{DASH}'", r"'\400'", r"'\777'", r"b'\400'", r"b'\777'"]:
        with warnings.catch_warnings(record=True) as exp_w:
            warnings.simplefilter("always")
            exp_val = ast.literal_eval(src)

        with warnings.catch_warnings(record=True) as got_w:
            warnings.simplefilter("always")
            got_val = fastliteral.literal_eval(src)

        assert strict_equal(got_val, exp_val)
        assert len(got_w) == len(exp_w) == 1
        assert got_w[0].category is expected_cat
        assert exp_w[0].category is expected_cat

        # Warning-as-error must also match CPython (promoted to SyntaxError).
        with warnings.catch_warnings():
            warnings.simplefilter("error")
            with pytest.raises(SyntaxError):
                ast.literal_eval(src)
            with pytest.raises(SyntaxError):
                fastliteral.literal_eval(src)

    # Valid escapes must emit no warnings.
    for clean_src in [r"'\377'", r"r'\d'", r"b'\xff'", r"'\N{EM DASH}'", r"'\é'"]:
        with warnings.catch_warnings(record=True) as w:
            warnings.simplefilter("always")
            assert strict_equal(fastliteral.literal_eval(clean_src), ast.literal_eval(clean_src))
            assert w == []


@pytest.mark.parametrize(
    "src",
    [
        r"['\d', f'x']",
        r"'\d' * 2",
        "'\\d'\n  ",
        r"'\d\q'",
        r"'\d\400'",
        r"b'\400\d'",
        r"'\d' '\q'",
        r"['\d', foo]",
        r"'\d' +",
        "[1,\n'\\d',\r\n'\\q',\r'\\z']",
    ],
)
def test_escape_warning_count_and_location(src: str) -> None:
    seen = []
    for fn in (ast.literal_eval, fastliteral.literal_eval):
        with warnings.catch_warnings(record=True) as caught:
            warnings.simplefilter("always")
            with contextlib.suppress(ValueError, SyntaxError):
                fn(src)
        seen.append([(w.category, w.filename, w.lineno) for w in caught])
    assert seen[0]
    assert seen[1] == seen[0]


@pytest.mark.parametrize("prefix", ["", "b", "r", "rb"])
@pytest.mark.parametrize("quote", ["'", '"""'])
@pytest.mark.parametrize("special", ["\\n", "\\\\", "\\\n", "\\\r\n", "\r\n", "\r", "\n", '"', "é"])
def test_special_bytes_at_every_block_offset(prefix: str, quote: str, special: str) -> None:
    # Strings are scanned in 16-byte blocks, so cover every position within and across them.
    for before in range(34):
        for after in (0, 1, 15, 16, 17):
            src = f"{prefix}{quote}{'a' * before}{special}{'b' * after}{quote}"
            expected, exp_exc, got, got_exc = _eval_both(src)
            assert type(got_exc) is type(exp_exc), src
            assert strict_equal(got, expected), src


def test_repeated_dict_keys() -> None:
    # Far more distinct keys than cache slots, so that colliding keys replace each other.
    keys = [f"k{i}" for i in range(2000)] + ["", "é", "x" * 64, "x" * 65, "a\n", "\0"]
    data = [dict.fromkeys(keys, i) for i in range(3)] + [{"id": i, "k1": "k2"} for i in range(4)]
    result = fastliteral.literal_eval(repr(data))
    assert strict_equal(result, data)
    assert next(iter(result[-1])) is next(iter(result[-2]))


def test_syntax_error_positions() -> None:
    with pytest.raises(SyntaxError) as exp_err:
        ast.literal_eval("[\n  1,\n  01\n]")
    with pytest.raises(SyntaxError) as got_err:
        fastliteral.literal_eval("[\n  1,\n  01\n]")
    assert got_err.value.lineno == exp_err.value.lineno == 3
    assert got_err.value.offset is not None and got_err.value.offset >= 1


def test_two_phase_error_precedence() -> None:
    # Unhashable TypeError before malformed Name -> TypeError
    with pytest.raises(TypeError):
        fastliteral.literal_eval("{[1]: 2, x: 3}")
    # Malformed Name before unhashable TypeError -> ValueError
    with pytest.raises(ValueError):
        fastliteral.literal_eval("{x: 3, [1]: 2}")
    # Syntax error anywhere wins over earlier TypeError or ValueError
    with pytest.raises(SyntaxError):
        fastliteral.literal_eval("{[1]: 2, 1+}")
    with pytest.raises(SyntaxError):
        fastliteral.literal_eval("[1, --5, 2+]")
    with pytest.raises(SyntaxError):
        fastliteral.literal_eval("[1, --5, 01]")
    with pytest.raises(SyntaxError):
        fastliteral.literal_eval('f"{1+}"')
    with pytest.raises(ValueError):
        fastliteral.literal_eval('f"{1}"')


def test_dynamic_int_max_str_digits() -> None:
    orig = sys.get_int_max_str_digits()
    try:
        sys.set_int_max_str_digits(640)
        assert fastliteral.literal_eval("1" * 640) == ast.literal_eval("1" * 640)
        with pytest.raises(SyntaxError):
            fastliteral.literal_eval("1" * 641)
        with pytest.raises(SyntaxError):
            fastliteral.literal_eval("[--5, " + "1" * 641 + "]")

        sys.set_int_max_str_digits(0)
        big = "9" * 5000
        assert fastliteral.literal_eval(big) == ast.literal_eval(big)
    finally:
        sys.set_int_max_str_digits(orig)


def test_lone_surrogates() -> None:
    for esc in [r'"\ud800"', r'"\U0000d800"', r'"\ud800" "abc"', r'["\udfff"]']:
        assert strict_equal(fastliteral.literal_eval(esc), ast.literal_eval(esc))

    with pytest.raises(UnicodeEncodeError):
        ast.literal_eval('"\ud800"')
    with pytest.raises(UnicodeEncodeError):
        fastliteral.literal_eval('"\ud800"')


def test_ast_node_and_non_str_inputs() -> None:
    expr = ast.parse("{'a': [1, (2, 3)], 's': set()}", mode="eval")
    assert strict_equal(fastliteral.literal_eval(expr), ast.literal_eval(expr))
    assert strict_equal(fastliteral.literal_eval(expr.body), ast.literal_eval(expr.body))

    bad_inputs: list[Any] = [123, None, b"123", [1, 2]]
    for bad in bad_inputs:
        with pytest.raises(ValueError):
            fastliteral.literal_eval(bad)
