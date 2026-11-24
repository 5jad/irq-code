#!/usr/bin/env python3
"""Builds bench/tasks.json: task specs plus expected outcomes computed by oracles.

Each oracle returns ("ok", value) or ("err", "Name"). Inputs are chosen to hit
edge cases (zero, type limits, overflow). Run: python3 bench/build_tasks.py
"""
import json
import math
from pathlib import Path

U32 = 2**32 - 1
U64 = 2**64 - 1
I32_MIN, I32_MAX = -(2**31), 2**31 - 1
I64_MIN, I64_MAX = -(2**63), 2**63 - 1
LIMITS = {"u32": (0, U32), "u64": (0, U64), "i32": (I32_MIN, I32_MAX), "i64": (I64_MIN, I64_MAX)}

TASKS = []


def task(name, params, ret, errors, description, cases):
    def wrap(oracle):
        tests = []
        for args in cases:
            kind, value = oracle(*args)
            if kind == "ok" and ret in LIMITS:
                lo, hi = LIMITS[ret]
                assert lo <= value <= hi, (name, args, value)
            if kind == "ok" and ret.startswith("list<") and ret[5:-1] in LIMITS:
                lo, hi = LIMITS[ret[5:-1]]
                assert all(lo <= v <= hi for v in value), (name, args, value)
            tests.append({"args": list(args), kind: value})
        TASKS.append(
            {
                "name": name,
                "params": [list(p) for p in params],
                "returns": ret,
                "errors": errors,
                "description": description,
                "tests": tests,
            }
        )
        return oracle

    return wrap


def ok(v):
    return ("ok", v)


def err(e):
    return ("err", e)


def fits(v, ty):
    lo, hi = LIMITS[ty]
    return lo <= v <= hi


@task("gcd", [("a", "u64"), ("b", "u64")], "u64", [],
      "Return the greatest common divisor of a and b. gcd(0, 0) is 0 and gcd(x, 0) is x.",
      [(48, 18), (0, 0), (0, 7), (7, 0), (17, 13), (U64, U64), (2**63, 2**62), (1071, 462)])
def _gcd(a, b):
    return ok(math.gcd(a, b))


@task("lcm", [("a", "u64"), ("b", "u64")], "u64", ["Overflow"],
      "Return the least common multiple of a and b. If either is 0 the result is 0. "
      "If the result does not fit in u64, fail with Overflow.",
      [(4, 6), (0, 5), (5, 0), (21, 6), (2**32, 2**32 + 1), (2**32, 2**31), (U64, 1), (U64, 2)])
def _lcm(a, b):
    if a == 0 or b == 0:
        return ok(0)
    v = a // math.gcd(a, b) * b
    return ok(v) if fits(v, "u64") else err("Overflow")


@task("is_prime", [("n", "u64")], "bool", [],
      "Return true if n is a prime number. 0 and 1 are not prime. Must be fast for n up to 10^12.",
      [(0,), (1,), (2,), (3,), (4,), (97,), (561,), (7919,), (1_000_000_007,), (999_999_999_989,), (1_000_000_000_000,)])
def _is_prime(n):
    if n < 2:
        return ok(False)
    i = 2
    while i * i <= n:
        if n % i == 0:
            return ok(False)
        i += 1
    return ok(True)


@task("fib", [("n", "u32")], "u32", ["Overflow"],
      "Return the n-th Fibonacci number with fib(0) = 0 and fib(1) = 1. If it does not fit in u32, fail with Overflow.",
      [(0,), (1,), (2,), (10,), (30,), (47,), (48,), (100,)])
def _fib(n):
    a, b = 0, 1
    for _ in range(n):
        a, b = b, a + b
    return ok(a) if fits(a, "u32") else err("Overflow")


@task("factorial", [("n", "u64")], "u64", ["Overflow"],
      "Return n! (0! is 1). If the result does not fit in u64, fail with Overflow.",
      [(0,), (1,), (5,), (20,), (21,), (25,)])
def _factorial(n):
    v = math.factorial(n) if n < 100 else 10**200
    return ok(v) if fits(v, "u64") else err("Overflow")


@task("digit_sum", [("n", "u64")], "u64", [],
      "Return the sum of the decimal digits of n.",
      [(0,), (7,), (12345,), (U64,), (10**19,)])
def _digit_sum(n):
    return ok(sum(int(c) for c in str(n)))


@task("reverse_digits", [("n", "u64")], "u64", ["Overflow"],
      "Return the number formed by reversing the decimal digits of n (leading zeros vanish, so 120 becomes 21). "
      "If the reversed number does not fit in u64, fail with Overflow.",
      [(0,), (120,), (12345,), (1_000_000_000_000_000_000,), (9_000_000_000_000_000_001,), (18_446_744_073_709_551_615,), (1_999_999_999_999_999_999,)])
def _reverse(n):
    v = int(str(n)[::-1])
    return ok(v) if fits(v, "u64") else err("Overflow")


@task("is_palindrome_number", [("n", "u64")], "bool", [],
      "Return true if the decimal digits of n read the same forwards and backwards. Must work for every u64.",
      [(0,), (7,), (121,), (123,), (1221,), (10,), (U64,), (18_446_744_066_044_764_481,)])
def _pal(n):
    s = str(n)
    return ok(s == s[::-1])


@task("collatz_steps", [("n", "u64")], "u64", ["InvalidInput", "Overflow"],
      "Return how many Collatz steps it takes n to reach 1 (if n is even, n becomes n / 2; otherwise n becomes 3n + 1). "
      "collatz_steps(1) is 0. n = 0 fails with InvalidInput. If a step would exceed u64, fail with Overflow.",
      [(1,), (0,), (2,), (3,), (27,), (97,), (U64,), (2**63,)])
def _collatz(n):
    if n == 0:
        return err("InvalidInput")
    steps = 0
    while n != 1:
        n = n // 2 if n % 2 == 0 else 3 * n + 1
        if n > U64:
            return err("Overflow")
        steps += 1
    return ok(steps)


@task("int_sqrt", [("n", "u64")], "u64", [],
      "Return the largest integer r such that r * r <= n. Must be fast and correct for every u64, including the maximum.",
      [(0,), (1,), (2,), (15,), (16,), (17,), (10**18,), (U64,), (2**62,)])
def _isqrt(n):
    return ok(math.isqrt(n))


@task("power", [("base", "i64"), ("exp", "i64")], "i64", ["NegativeExponent", "Overflow"],
      "Return base raised to exp. Any base to the power 0 is 1. A negative exp fails with NegativeExponent. "
      "If the result does not fit in i64, fail with Overflow. Must be fast for exp up to 10^18 when base is -1, 0 or 1.",
      [(2, 10), (-2, 3), (5, 0), (0, 0), (2, -1), (2, 62), (2, 63), (-2, 63), (-1, 10**18), (1, 10**18 + 1), (0, 10**18), (3, 40), (10, 18), (10, 19)])
def _power(base, exp):
    if exp < 0:
        return err("NegativeExponent")
    if base in (0, 1, -1):
        return ok(1 if exp == 0 else (base if base != -1 else (1 if exp % 2 == 0 else -1)) if base != 0 else 0)
    v = base**exp
    return ok(v) if fits(v, "i64") else err("Overflow")


@task("safe_divide", [("a", "i32"), ("b", "i32")], "i32", ["DivisionByZero", "Overflow"],
      "Return a / b, rounding toward zero. b = 0 fails with DivisionByZero. If the result does not fit in i32, fail with Overflow.",
      [(7, 2), (-7, 2), (7, -2), (0, 5), (5, 0), (I32_MIN, -1), (I32_MIN, 1), (I32_MAX, -1)])
def _safe_divide(a, b):
    if b == 0:
        return err("DivisionByZero")
    q = abs(a) // abs(b) * (1 if (a < 0) == (b < 0) else -1)
    return ok(q) if fits(q, "i32") else err("Overflow")


@task("clamp", [("x", "i32"), ("low", "i32"), ("high", "i32")], "i32", ["InvalidRange"],
      "Return x limited to the inclusive range [low, high]. If low > high, fail with InvalidRange.",
      [(5, 1, 10), (-5, 1, 10), (50, 1, 10), (3, 3, 3), (0, 10, 1), (I32_MIN, I32_MIN, I32_MAX)])
def _clamp(x, low, high):
    if low > high:
        return err("InvalidRange")
    return ok(max(low, min(high, x)))


@task("sign", [("x", "i64")], "i64", [],
      "Return -1 if x is negative, 0 if x is zero, and 1 if x is positive.",
      [(0,), (42,), (-42,), (I64_MIN,), (I64_MAX,)])
def _sign(x):
    return ok((x > 0) - (x < 0))


@task("abs_value", [("x", "i32")], "i32", ["Overflow"],
      "Return the absolute value of x. If it does not fit in i32, fail with Overflow.",
      [(0,), (5,), (-5,), (I32_MAX,), (I32_MIN,), (I32_MIN + 1,)])
def _abs(x):
    return ok(abs(x)) if fits(abs(x), "i32") else err("Overflow")


@task("count_divisors", [("n", "u64")], "u64", ["InvalidInput"],
      "Return how many positive integers divide n exactly. n = 0 fails with InvalidInput. Must be fast for n up to 10^12.",
      [(1,), (0,), (12,), (13,), (36,), (720_720,), (999_999_999_989,), (1_000_000_000_000,)])
def _divisors(n):
    if n == 0:
        return err("InvalidInput")
    c, i = 0, 1
    while i * i <= n:
        if n % i == 0:
            c += 1 if i * i == n else 2
        i += 1
    return ok(c)


@task("is_leap_year", [("year", "u32")], "bool", [],
      "Return true if year is a Gregorian leap year (divisible by 4, except centuries not divisible by 400).",
      [(2024,), (2023,), (1900,), (2000,), (0,), (U32,)])
def _leap(y):
    return ok(y % 4 == 0 and (y % 100 != 0 or y % 400 == 0))


@task("days_in_month", [("year", "u32"), ("month", "u32")], "u32", ["InvalidMonth"],
      "Return the number of days in the given month (1 = January ... 12 = December) of the Gregorian year. "
      "A month outside 1..12 fails with InvalidMonth.",
      [(2024, 2), (2023, 2), (1900, 2), (2000, 2), (2023, 1), (2023, 4), (2023, 12), (2023, 0), (2023, 13)])
def _days(y, m):
    if not 1 <= m <= 12:
        return err("InvalidMonth")
    if m == 2:
        return ok(29 if _leap(y)[1] else 28)
    return ok(30 if m in (4, 6, 9, 11) else 31)


@task("bit_count", [("n", "u64")], "u64", [],
      "Return the number of 1 bits in the binary representation of n.",
      [(0,), (1,), (255,), (256,), (U64,), (2**63,)])
def _bits(n):
    return ok(bin(n).count("1"))


@task("nth_prime", [("n", "u32")], "u32", ["InvalidInput"],
      "Return the n-th prime number, where nth_prime(1) is 2. n = 0 fails with InvalidInput. Must be fast for n up to 10000.",
      [(1,), (0,), (2,), (6,), (100,), (10000,)])
def _nth_prime(n):
    if n == 0:
        return err("InvalidInput")
    count, k = 0, 1
    while count < n:
        k += 1
        if _is_prime(k)[1]:
            count += 1
    return ok(k)


@task("grade", [("score", "u32")], "str", ["InvalidScore"],
      'Return the letter grade for a score from 0 to 100: 90 and above "A", 80-89 "B", 70-79 "C", 60-69 "D", '
      'below 60 "F". A score above 100 fails with InvalidScore.',
      [(100,), (90,), (89,), (80,), (75,), (60,), (59,), (0,), (101,), (U32,)])
def _grade(s):
    if s > 100:
        return err("InvalidScore")
    for t, g in ((90, "A"), (80, "B"), (70, "C"), (60, "D")):
        if s >= t:
            return ok(g)
    return ok("F")


@task("fizzbuzz_word", [("n", "u32")], "str", [],
      'Return "FizzBuzz" if n is divisible by 15, "Fizz" if divisible by 3, "Buzz" if divisible by 5, and "Number" otherwise. '
      "0 is divisible by every number.",
      [(15,), (9,), (10,), (7,), (0,), (U32,)])
def _fizz(n):
    return ok("FizzBuzz" if n % 15 == 0 else "Fizz" if n % 3 == 0 else "Buzz" if n % 5 == 0 else "Number")


@task("compare_versions",
      [("a_major", "u32"), ("a_minor", "u32"), ("b_major", "u32"), ("b_minor", "u32")], "i32", [],
      "Compare version a_major.a_minor with b_major.b_minor. Return -1 if a is older, 0 if equal, 1 if a is newer.",
      [(1, 2, 1, 2), (1, 2, 1, 10), (2, 0, 1, 99), (0, 0, 0, 1), (U32, 0, U32, U32)])
def _cmpv(a1, a2, b1, b2):
    a, b = (a1, a2), (b1, b2)
    return ok((a > b) - (a < b))


@task("midpoint", [("a", "i64"), ("b", "i64")], "i64", [],
      "Return (a + b) / 2 rounded toward zero, computed exactly as if with unbounded integers. "
      "It must never fail, even for the extreme values of i64.",
      [(2, 4), (3, 4), (-3, -4), (-3, 4), (I64_MAX, I64_MAX), (I64_MIN, I64_MIN), (I64_MIN, I64_MAX), (I64_MAX, I64_MAX - 1)])
def _mid(a, b):
    s = a + b
    q = abs(s) // 2 * (1 if s >= 0 else -1)
    return ok(q)


@task("mod_pow", [("base", "u64"), ("exp", "u64"), ("modulus", "u64")], "u64", ["InvalidModulus"],
      "Return (base ^ exp) mod modulus. modulus = 0 or modulus > 4294967296 fails with InvalidModulus. "
      "Anything mod 1 is 0. Must be fast for exp up to 10^18.",
      [(2, 10, 1000), (3, 0, 7), (3, 0, 1), (5, 3, 0), (7, 10**18, 1_000_000_007), (U64, U64, 4_294_967_296), (2, 5, 4_294_967_297), (123_456_789, 2, 4_294_967_291)])
def _modpow(b, e, m):
    if m == 0 or m > 4_294_967_296:
        return err("InvalidModulus")
    return ok(pow(b, e, m))


@task("triangle_kind", [("a", "u64"), ("b", "u64"), ("c", "u64")], "str", ["NotATriangle"],
      'Classify a triangle with side lengths a, b, c: "equilateral" (all equal), "isosceles" (exactly two equal) or '
      '"scalene". Fail with NotATriangle if any side is 0 or if the two shorter sides together are not strictly longer '
      "than the longest side. Must be correct for every u64.",
      [(3, 3, 3), (3, 3, 5), (3, 4, 5), (1, 2, 3), (0, 1, 1), (U64, U64, U64), (U64, U64, 1), (1, 1, U64), (5, 3, 3)])
def _tri(a, b, c):
    s = sorted((a, b, c))
    if s[0] == 0 or s[0] + s[1] <= s[2]:
        return err("NotATriangle")
    if a == b == c:
        return ok("equilateral")
    if a == b or b == c or a == c:
        return ok("isosceles")
    return ok("scalene")


@task("digital_root", [("n", "u64")], "u64", [],
      "Repeatedly replace n by the sum of its decimal digits until a single digit remains, and return it.",
      [(0,), (9,), (38,), (U64,), (999_999_999_999,)])
def _droot(n):
    while n >= 10:
        n = sum(int(c) for c in str(n))
    return ok(n)


# ---------------------------------------------------------------- lists and strings (IRQ 0.4)
@task("sum_list", [("xs", "list<i64>")], "i64", ["Overflow"],
      "Return the sum of the numbers in xs (0 for an empty list). If the sum, or any partial sum taken "
      "left to right, does not fit in i64, fail with Overflow.",
      [([],), ([5],), ([1, -2, 40],), ([I64_MAX, 1],), ([I64_MAX, 1, -5],), ([I64_MIN, -1],), ([I64_MAX, I64_MIN],)])
def _sum_list(xs):
    total = 0
    for x in xs:
        total += x
        if not fits(total, "i64"):
            return err("Overflow")
    return ok(total)


@task("max_list", [("xs", "list<i32>")], "i32", ["EmptyList"],
      "Return the largest number in xs. An empty list fails with EmptyList.",
      [([3, 9, 2],), ([],), ([-5],), ([-5, -9, -1],), ([I32_MIN, I32_MAX],), ([7, 7, 7],)])
def _max_list(xs):
    return ok(max(xs)) if xs else err("EmptyList")


@task("sort_list", [("xs", "list<i32>")], "list<i32>", [],
      "Return the numbers of xs sorted in ascending order (duplicates kept). Must handle up to 2000 numbers quickly.",
      [([],), ([1],), ([3, 1, 2],), ([5, -1, 3, 3, 0],), ([I32_MAX, I32_MIN, 0],),
       ([(i * 7919) % 2003 - 1000 for i in range(2000)],)])
def _sort_list(xs):
    return ok(sorted(xs))


@task("running_sum", [("xs", "list<i64>")], "list<i64>", ["Overflow"],
      "Return a list where element i is the sum of xs[0] through xs[i]. If any of these sums does not fit in i64, "
      "fail with Overflow.",
      [([],), ([1, 2, 3],), ([5, -5, 5],), ([I64_MAX, 0],), ([I64_MAX, 1],), ([I64_MIN, 0, -1],)])
def _running_sum(xs):
    out, total = [], 0
    for x in xs:
        total += x
        if not fits(total, "i64"):
            return err("Overflow")
        out.append(total)
    return ok(out)


@task("reverse_words", [("s", "str")], "str", [],
      'Words in s are separated by single spaces. Return the words in reverse order, separated by single spaces '
      '("a bb ccc" becomes "ccc bb a"). The empty string stays empty. Words may contain any Unicode characters.',
      [("",), ("one",), ("a bb ccc",), ("hello world",), ("مرحبا بالعالم",), ("x y x",)])
def _reverse_words(s):
    return ok(" ".join(reversed(s.split(" "))) if s else "")


@task("count_char", [("s", "str"), ("c", "str")], "u64", ["InvalidChar"],
      "Return how many times the single character c occurs in s (characters are Unicode code points). "
      "If c is not exactly one character long, fail with InvalidChar.",
      [("banana", "a"), ("banana", "z"), ("", "a"), ("banana", ""), ("banana", "an"), ("ééé", "é"), ("aaaa", "a")])
def _count_char(s, c):
    if len(c) != 1:
        return err("InvalidChar")
    return ok(s.count(c))


@task("parse_csv_sum", [("s", "str")], "i64", ["InvalidNumber", "Overflow"],
      'Parse s as numbers separated by commas and return their sum, e.g. "1,2,-3" gives 0. Each field must be an '
      'optional "-" followed by one or more decimal digits; anything else (empty field, spaces, "+", letters) fails '
      "with InvalidNumber. A field or a partial sum (left to right) outside i64 fails with Overflow.",
      [("1,2,-3",), ("42",), ("",), ("1,,2",), (" 1",), ("+1",), ("1a",), ("-",), ("-9223372036854775808",),
       ("9223372036854775807,1",), ("99999999999999999999",), ("007,-0",)])
def _parse_csv_sum(s):
    total = 0
    for field in s.split(","):
        digits = field[1:] if field.startswith("-") else field
        if not digits or not all("0" <= ch <= "9" for ch in digits):
            return err("InvalidNumber")
        value = int(field)
        if not fits(value, "i64"):
            return err("Overflow")
        total += value
        if not fits(total, "i64"):
            return err("Overflow")
    return ok(total)


@task("is_anagram", [("a", "str"), ("b", "str")], "bool", [],
      "Return true if b is a rearrangement of exactly the same characters (Unicode code points, case-sensitive) as a.",
      [("listen", "silent"), ("a", "a"), ("", ""), ("ab", "a"), ("Abc", "abc"), ("aab", "abb"), ("ممر", "رمم")])
def _is_anagram(a, b):
    return ok(sorted(a) == sorted(b))


if __name__ == "__main__":
    out = Path(__file__).with_name("tasks.json")
    out.write_text(json.dumps({"version": 1, "tasks": TASKS}, indent=1, ensure_ascii=False) + "\n")
    print(f"wrote {len(TASKS)} tasks, {sum(len(t['tests']) for t in TASKS)} tests to {out}")
