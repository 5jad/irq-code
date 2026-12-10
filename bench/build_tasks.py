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


# ---------------------------------------------------------------- numbers and dates (batch 2)
@task("sum_of_squares", [("n", "u64")], "u64", ["Overflow"],
      "Return 1*1 + 2*2 + ... + n*n (0 for n = 0). If the result does not fit in u64, fail with Overflow.",
      [(0,), (1,), (3,), (100,), (3_810_779,), (3_810_780,), (10**7,), (U64,)])
def _sum_of_squares(n):
    v = n * (n + 1) * (2 * n + 1) // 6
    return ok(v) if fits(v, "u64") else err("Overflow")


@task("count_primes_below", [("n", "u32")], "u32", [],
      "Return how many prime numbers are strictly less than n. Must be fast for n up to 2000000.",
      [(0,), (1,), (2,), (3,), (10,), (100,), (7920,), (2_000_000,)])
def _count_primes_below(n):
    if n < 3:
        return ok(0)
    sieve = bytearray([1]) * n
    sieve[0] = sieve[1] = 0
    for i in range(2, int(n**0.5) + 1):
        if sieve[i]:
            sieve[i * i::i] = bytearray(len(range(i * i, n, i)))
    return ok(sum(sieve))


@task("is_perfect", [("n", "u64")], "bool", [],
      "Return true if n is a perfect number: n > 0 and n equals the sum of its divisors smaller than n "
      "(6 = 1 + 2 + 3). Must be fast for n up to 10^12.",
      [(0,), (1,), (6,), (28,), (12,), (8128,), (33_550_336,), (8_589_869_056,), (999_999_999_989,)])
def _is_perfect(n):
    if n < 2:
        return ok(False)
    total, i = 1, 2
    while i * i <= n:
        if n % i == 0:
            total += i
            if i != n // i:
                total += n // i
        i += 1
    return ok(total == n)


@task("to_binary", [("n", "u64")], "str", [],
      'Return n written in base 2, without leading zeros ("0" for 0, "101" for 5).',
      [(0,), (1,), (5,), (1024,), (U64,), (2**63,)])
def _to_binary(n):
    return ok(bin(n)[2:])


@task("parse_binary", [("s", "str")], "u64", ["InvalidDigit", "Overflow"],
      'Return the number written in base 2 by s ("101" is 5; leading zeros are allowed). s must be non-empty and '
      "contain only 0 and 1, otherwise fail with InvalidDigit. If the value does not fit in u64, fail with Overflow.",
      [("0",), ("101",), ("",), ("12",), (" 1",), ("1" * 64,), ("1" + "0" * 64,), ("0" * 70 + "11",), ("١",)])
def _parse_binary(s):
    if not s or any(c not in "01" for c in s):
        return err("InvalidDigit")
    v = int(s, 2)
    return ok(v) if fits(v, "u64") else err("Overflow")


ROMAN = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"),
         (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")]


def roman(n):
    out = ""
    for value, letters in ROMAN:
        while n >= value:
            out += letters
            n -= value
    return out


@task("to_roman", [("n", "u32")], "str", ["OutOfRange"],
      'Return n as a Roman numeral in standard form (4 is "IV", 1994 is "MCMXCIV"). n must be from 1 to 3999, '
      "otherwise fail with OutOfRange.",
      [(1,), (4,), (9,), (14,), (40,), (1994,), (3999,), (0,), (4000,), (U32,)])
def _to_roman(n):
    return ok(roman(n)) if 1 <= n <= 3999 else err("OutOfRange")


@task("from_roman", [("s", "str")], "u32", ["InvalidRoman"],
      'Return the value of the Roman numeral s ("MCMXCIV" is 1994). s must be the standard form of a number from 1 '
      'to 3999 (as to_roman would write it): "IIII", "IC", "" or lowercase letters fail with InvalidRoman.',
      [("I",), ("IV",), ("MCMXCIV",), ("MMMCMXCIX",), ("",), ("IIII",), ("IC",), ("iv",), ("VX",), ("MMMM",), ("XLX",)])
def _from_roman(s):
    for n in range(1, 4000):
        if roman(n) == s:
            return ok(n)
    return err("InvalidRoman")


@task("digit_count", [("n", "u64")], "u32", [],
      "Return how many decimal digits n has (0 has one digit).",
      [(0,), (9,), (10,), (99,), (100,), (U64,), (10**19,), (10**19 - 1,)])
def _digit_count(n):
    return ok(len(str(n)))


@task("next_power_of_two", [("n", "u64")], "u64", ["Overflow"],
      "Return the smallest power of two that is greater than or equal to n (1 for n = 0 and n = 1). If it does not "
      "fit in u64, fail with Overflow.",
      [(0,), (1,), (2,), (3,), (1000,), (2**63,), (2**63 + 1,), (U64,)])
def _next_pow2(n):
    p = 1
    while p < n:
        p *= 2
    return ok(p) if fits(p, "u64") else err("Overflow")


@task("gcd_list", [("xs", "list<u64>")], "u64", [],
      "Return the greatest common divisor of all numbers in xs. The empty list gives 0, and zeros do not change "
      "the result (gcd of [0, 6] is 6).",
      [([],), ([0],), ([12, 18, 24],), ([7],), ([0, 6],), ([U64, U64],), ([2**63, 2**62, 6],), ([17, 34, 51, 4],)])
def _gcd_list(xs):
    g = 0
    for x in xs:
        g = math.gcd(g, x)
    return ok(g)


@task("mean_truncated", [("xs", "list<i64>")], "i64", ["EmptyList"],
      "Return the average of xs, rounded toward zero (the average of [1, 2] is 1, of [-1, -2] is -1). The exact "
      "average always fits in i64, even when the sum does not. An empty list fails with EmptyList.",
      [([],), ([5],), ([1, 2],), ([-1, -2],), ([I64_MAX, I64_MAX],), ([I64_MIN, I64_MIN, I64_MIN],),
       ([I64_MAX, I64_MIN],), ([I64_MAX, I64_MAX, -3],), ([7, -2, 0, 9],)])
def _mean_truncated(xs):
    if not xs:
        return err("EmptyList")
    s, n = sum(xs), len(xs)
    q = abs(s) // n
    return ok(q if s >= 0 else -q)


@task("tribonacci", [("n", "u32")], "u64", ["Overflow"],
      "Return the n-th tribonacci number: t(0) = 0, t(1) = 0, t(2) = 1, and t(n) = t(n-1) + t(n-2) + t(n-3). "
      "If it does not fit in u64, fail with Overflow.",
      [(0,), (1,), (2,), (3,), (10,), (73,), (74,), (500,)])
def _tribonacci(n):
    a, b, c = 0, 0, 1
    for _ in range(n):
        a, b, c = b, c, a + b + c
    return ok(a) if fits(a, "u64") else err("Overflow")


@task("digit_sum_base", [("n", "u64"), ("base", "u32")], "u64", ["InvalidBase"],
      "Return the sum of the digits of n written in the given base (n = 10 in base 2 is 1010, so 2). base must be "
      "from 2 to 36, otherwise fail with InvalidBase.",
      [(10, 2), (0, 10), (255, 16), (U64, 2), (U64, 36), (12345, 10), (5, 1), (5, 37), (5, 0)])
def _digit_sum_base(n, base):
    if not 2 <= base <= 36:
        return err("InvalidBase")
    t = 0
    while n:
        t += n % base
        n //= base
    return ok(t)


@task("is_armstrong", [("n", "u64")], "bool", [],
      "Return true if n equals the sum of its decimal digits each raised to the power of the number of digits "
      "(153 = 1^3 + 5^3 + 3^3). Must be correct for every u64, where these sums can exceed u64.",
      [(0,), (9,), (10,), (153,), (370,), (9474,), (9475,), (4_679_307_774,), (U64,), (99_999_999_999_999_999,)])
def _is_armstrong(n):
    s = str(n)
    return ok(sum(int(c) ** len(s) for c in s) == n)


@task("safe_multiply", [("a", "i64"), ("b", "i64")], "i64", ["Overflow"],
      "Return a * b, or fail with Overflow if the product does not fit in i64.",
      [(3, -4), (0, I64_MIN), (I64_MIN, 1), (I64_MIN, -1), (-1, I64_MIN), (I64_MAX, 2), (3_037_000_499, 3_037_000_499),
       (3_037_000_500, 3_037_000_500), (-(2**32), 2**31)])
def _safe_multiply(a, b):
    v = a * b
    return ok(v) if fits(v, "i64") else err("Overflow")


@task("is_power_of", [("n", "u64"), ("base", "u64")], "bool", ["InvalidBase"],
      "Return true if n equals base^k for some k >= 0 (so 1 is a power of every base). base must be at least 2, "
      "otherwise fail with InvalidBase.",
      [(1, 2), (8, 2), (12, 2), (0, 3), (81, 3), (3**40, 3), (3**40 + 1, 3), (2**63, 2), (U64, U64), (5, 1), (5, 0)])
def _is_power_of(n, base):
    if base < 2:
        return err("InvalidBase")
    p = 1
    while p < n:
        p *= base
    return ok(p == n)


def leap(y):
    return y % 4 == 0 and (y % 100 != 0 or y % 400 == 0)


def valid_date(y, m, d):
    import calendar
    return 1 <= y <= 9999 and 1 <= m <= 12 and 1 <= d <= calendar.monthrange(y, m)[1]


@task("day_of_year", [("year", "u32"), ("month", "u32"), ("day", "u32")], "u32", ["InvalidDate"],
      "Return the day number within the year for the Gregorian date (January 1 is 1, December 31 of a leap year is "
      "366). year must be from 1 to 9999, and the date must exist, otherwise fail with InvalidDate.",
      [(2024, 1, 1), (2024, 12, 31), (2023, 12, 31), (2024, 3, 1), (1900, 3, 1), (2000, 2, 29), (1900, 2, 29),
       (2024, 13, 1), (2024, 4, 31), (0, 1, 1), (2024, 1, 0)])
def _day_of_year(y, m, d):
    import datetime
    if not valid_date(y, m, d):
        return err("InvalidDate")
    return ok(datetime.date(y, m, d).timetuple().tm_yday)


@task("weekday_name", [("year", "u32"), ("month", "u32"), ("day", "u32")], "str", ["InvalidDate"],
      'Return the English name of the weekday ("Monday" ... "Sunday") of the date in the proleptic Gregorian '
      "calendar. year must be from 1 to 9999, and the date must exist, otherwise fail with InvalidDate.",
      [(2024, 1, 1), (2000, 2, 29), (1, 1, 1), (9999, 12, 31), (1969, 7, 20), (2023, 2, 29), (10000, 1, 1)])
def _weekday_name(y, m, d):
    import datetime
    if not valid_date(y, m, d):
        return err("InvalidDate")
    return ok(datetime.date(y, m, d).strftime("%A"))


@task("format_duration", [("seconds", "u64")], "str", [],
      'Return the duration as hours, minutes and seconds: "H:MM:SS" with minutes and seconds two digits and hours '
      'as many digits as needed (0 is "0:00:00", 3661 is "1:01:01").',
      [(0,), (59,), (3661,), (86_399,), (360_000,), (U64,)])
def _format_duration(s):
    return ok(f"{s // 3600}:{s % 3600 // 60:02d}:{s % 60:02d}")


@task("count_leap_years", [("first", "u32"), ("last", "u32")], "u32", ["InvalidRange"],
      "Return how many Gregorian leap years there are from year first to year last, both included. If first is "
      "greater than last, fail with InvalidRange.",
      [(2000, 2000), (1900, 1900), (1, 2024), (2001, 2003), (0, 0), (0, U32), (5, 4), (1896, 1904)])
def _count_leap_years(a, b):
    if a > b:
        return err("InvalidRange")
    f = lambda y: y // 4 - y // 100 + y // 400 + 1  # leap years in [0, y]
    return ok(f(b) - (f(a - 1) if a > 0 else 0))


# ---------------------------------------------------------------- lists (batch 2)
BIG = [(i * 7919) % 2003 - 1000 for i in range(2000)]


@task("second_largest", [("xs", "list<i64>")], "i64", ["NotEnough"],
      "Return the second largest distinct value in xs ([5, 9, 9, 7] gives 7). If xs has fewer than two distinct "
      "values, fail with NotEnough.",
      [([5, 9, 9, 7],), ([],), ([3],), ([4, 4, 4],), ([I64_MIN, I64_MAX],), ([1, 2],), ([-3, -1, -2],)])
def _second_largest(xs):
    d = sorted(set(xs))
    return ok(d[-2]) if len(d) >= 2 else err("NotEnough")


@task("dedupe", [("xs", "list<i64>")], "list<i64>", [],
      "Return xs without repeated values, keeping the first occurrence of each value in its original order "
      "([3, 1, 3, 2, 1] gives [3, 1, 2]). Must handle 2000 numbers quickly.",
      [([],), ([3, 1, 3, 2, 1],), ([7, 7, 7],), ([I64_MIN, I64_MAX, I64_MIN],), (BIG,)])
def _dedupe(xs):
    seen, out = set(), []
    for x in xs:
        if x not in seen:
            seen.add(x)
            out.append(x)
    return ok(out)


@task("rotate_left", [("xs", "list<i32>"), ("k", "u64")], "list<i32>", [],
      "Return xs rotated left by k positions ([1, 2, 3, 4] by 1 gives [2, 3, 4, 1]). k may be larger than the "
      "length; rotating an empty list gives an empty list.",
      [([1, 2, 3, 4], 1), ([1, 2, 3, 4], 0), ([1, 2, 3, 4], 6), ([], 5), ([9], U64), ([1, 2, 3], U64)])
def _rotate_left(xs, k):
    if not xs:
        return ok([])
    k %= len(xs)
    return ok(xs[k:] + xs[:k])


@task("merge_sorted", [("a", "list<i32>"), ("b", "list<i32>")], "list<i32>", ["NotSorted"],
      "a and b should each be sorted in ascending order (equal neighbours allowed). Return one ascending list with "
      "all elements of both. If a or b is not sorted, fail with NotSorted.",
      [([1, 3, 5], [2, 4]), ([], []), ([], [1, 1]), ([2, 1], [3]), ([1], [3, 2]), ([I32_MIN, 0], [I32_MIN, I32_MAX]),
       ([1, 2, 2], [2])])
def _merge_sorted(a, b):
    if a != sorted(a) or b != sorted(b):
        return err("NotSorted")
    return ok(sorted(a + b))


@task("median_low", [("xs", "list<i64>")], "i64", ["EmptyList"],
      "Return the median of xs: the middle value after sorting, or for an even count the average of the two middle "
      "values rounded down (toward negative infinity), computed without overflow. An empty list fails with EmptyList.",
      [([],), ([3, 1, 2],), ([4, 1, 3, 2],), ([1, 2],), ([-1, -2],), ([I64_MAX, I64_MAX - 2],),
       ([I64_MIN, I64_MAX],), ([I64_MIN, I64_MIN + 1],), (BIG,)])
def _median_low(xs):
    if not xs:
        return err("EmptyList")
    s = sorted(xs)
    n = len(s)
    if n % 2:
        return ok(s[n // 2])
    return ok((s[n // 2 - 1] + s[n // 2]) // 2)


@task("mode", [("xs", "list<i32>")], "i32", ["EmptyList"],
      "Return the value that occurs most often in xs; on a tie, the smallest of those values. An empty list fails "
      "with EmptyList.",
      [([],), ([1, 2, 2, 3],), ([5, 4],), ([7],), ([3, 3, 1, 1, 2],), ([I32_MAX, I32_MIN, I32_MAX],), (BIG,)])
def _mode(xs):
    if not xs:
        return err("EmptyList")
    from collections import Counter
    c = Counter(xs)
    best = max(c.values())
    return ok(min(v for v, n in c.items() if n == best))


@task("longest_increasing_run", [("xs", "list<i64>")], "u64", [],
      "Return the length of the longest run of consecutive elements that strictly increase ([1, 2, 2, 3, 4, 1] "
      "gives 3, for 2, 3, 4). An empty list gives 0.",
      [([],), ([5],), ([1, 2, 2, 3, 4, 1],), ([3, 2, 1],), ([1, 2, 3, 4],), ([I64_MIN, 0, I64_MAX, I64_MAX],)])
def _longest_increasing_run(xs):
    best = cur = 0
    for i, x in enumerate(xs):
        cur = cur + 1 if i > 0 and x > xs[i - 1] else 1
        best = max(best, cur)
    return ok(best)


@task("max_subarray_sum", [("xs", "list<i32>")], "i64", ["EmptyList"],
      "Return the largest sum of a non-empty run of consecutive elements of xs ([-2, 1, -3, 4, -1, 2, 1, -5, 4] "
      "gives 6). An empty list fails with EmptyList. Must handle 2000 numbers quickly.",
      [([],), ([-2, 1, -3, 4, -1, 2, 1, -5, 4],), ([-5],), ([-3, -1, -2],), ([I32_MAX, I32_MAX, I32_MAX],),
       ([I32_MIN, I32_MIN],), (BIG,)])
def _max_subarray_sum(xs):
    if not xs:
        return err("EmptyList")
    best = cur = xs[0]
    for x in xs[1:]:
        cur = max(x, cur + x)
        best = max(best, cur)
    return ok(best)


@task("pair_with_sum", [("xs", "list<i64>"), ("target", "i64")], "list<u64>", ["NotFound"],
      "Find positions i < j with xs[i] + xs[j] equal to target (the exact sum, even where it would not fit in i64). "
      "Return [i, j] for the smallest j, and for that j the smallest i. If there is none, fail with NotFound.",
      [([2, 7, 11, 15], 9), ([3, 3], 6), ([1, 2, 3], 7), ([], 0), ([5, 1, 4, 1], 5), ([I64_MAX, 1, -1], I64_MAX - 1),
       ([I64_MAX, I64_MAX], -2), ([I64_MIN, -1, 0], I64_MIN)])
def _pair_with_sum(xs, target):
    for j in range(len(xs)):
        for i in range(j):
            if xs[i] + xs[j] == target:
                return ok([i, j])
    return err("NotFound")


@task("chunk_sums", [("xs", "list<i64>"), ("size", "u64")], "list<i64>", ["InvalidSize", "Overflow"],
      "Split xs into consecutive chunks of size elements (the last chunk may be shorter) and return the sum of each "
      "chunk. size 0 fails with InvalidSize. If a chunk's sum, or a partial sum within it taken left to right, does "
      "not fit in i64, fail with Overflow.",
      [([1, 2, 3, 4, 5], 2), ([], 3), ([1, 2], 0), ([1, 2, 3], 5), ([I64_MAX, 1], 1), ([I64_MAX, 1], 2),
       ([I64_MAX, -1, 1], 3)])
def _chunk_sums(xs, size):
    if size == 0:
        return err("InvalidSize")
    out = []
    for start in range(0, len(xs), size):
        total = 0
        for x in xs[start:start + size]:
            total += x
            if not fits(total, "i64"):
                return err("Overflow")
        out.append(total)
    return ok(out)


@task("is_sorted", [("xs", "list<i64>")], "bool", [],
      "Return true if every element of xs is less than or equal to the next one (an empty list is sorted).",
      [([],), ([1],), ([1, 2, 2, 3],), ([3, 2],), ([I64_MIN, I64_MAX],), ([1, 3, 2, 4],)])
def _is_sorted(xs):
    return ok(all(xs[i] <= xs[i + 1] for i in range(len(xs) - 1)))


@task("count_inversions", [("xs", "list<i32>")], "u64", [],
      "Return the number of pairs of positions i < j with xs[i] > xs[j]. Must handle 2000 numbers quickly.",
      [([],), ([1, 2, 3],), ([3, 2, 1],), ([2, 4, 1, 3, 5],), ([1, 1, 1],), (BIG,)])
def _count_inversions(xs):
    n = len(xs)
    return ok(sum(1 for i in range(n) for j in range(i + 1, n) if xs[i] > xs[j]))


@task("arith_range", [("start", "i64"), ("stop", "i64"), ("step", "i64")], "list<i64>", ["InvalidStep", "TooLong"],
      "Return start, start + step, start + 2*step, ... up to but not including stop (counting down when step is "
      "negative), like Python's range. step 0 fails with InvalidStep. If the result would have more than 10000 "
      "elements, fail with TooLong. Must work near the limits of i64.",
      [(0, 5, 1), (5, 0, -2), (0, 0, 1), (3, 1, 1), (0, 1, 0), (0, 10001, 1), (0, 10000, 1),
       (I64_MAX - 2, I64_MAX, 1), (I64_MIN + 3, I64_MIN, -2), (I64_MIN, I64_MAX, I64_MAX), (0, I64_MAX, 1)])
def _arith_range(start, stop, step):
    if step == 0:
        return err("InvalidStep")
    r = range(start, stop, step)
    if len(r) > 10000:
        return err("TooLong")
    return ok(list(r))


@task("product_list", [("xs", "list<i64>")], "i64", ["Overflow"],
      "Return the product of xs (1 for an empty list), multiplying left to right. If any partial product does not "
      "fit in i64, fail with Overflow, even if a later 0 would make the result small.",
      [([],), ([2, 3, 4],), ([-2, 5],), ([I64_MAX, 1],), ([I64_MAX, 2, 0],), ([0, I64_MAX, 2],), ([I64_MIN, -1],),
       ([-(2**32), 2**31],)])
def _product_list(xs):
    p = 1
    for x in xs:
        p *= x
        if not fits(p, "i64"):
            return err("Overflow")
    return ok(p)


@task("zip_sum", [("a", "list<i64>"), ("b", "list<i64>")], "list<i64>", ["LengthMismatch", "Overflow"],
      "Return the list of a[i] + b[i]. If a and b have different lengths, fail with LengthMismatch. If a sum does "
      "not fit in i64, fail with Overflow.",
      [([1, 2], [10, 20]), ([], []), ([1], []), ([I64_MAX], [1]), ([I64_MIN], [I64_MAX]), ([1, 2, 3], [3, 2, 1])])
def _zip_sum(a, b):
    if len(a) != len(b):
        return err("LengthMismatch")
    out = [x + y for x, y in zip(a, b)]
    return ok(out) if all(fits(v, "i64") for v in out) else err("Overflow")


@task("prefix_max", [("xs", "list<i64>")], "list<i64>", [],
      "Return a list where element i is the largest of xs[0] through xs[i].",
      [([],), ([3, 1, 4, 1, 5],), ([5, 4, 3],), ([I64_MIN, I64_MIN],), ([-1, I64_MAX, 0],)])
def _prefix_max(xs):
    out, best = [], None
    for x in xs:
        best = x if best is None else max(best, x)
        out.append(best)
    return ok(out)


@task("find_peak", [("xs", "list<i64>")], "u64", ["NotFound"],
      "Return the first position i whose element is strictly greater than each neighbour it has (the first and "
      "last elements have one neighbour; a single element is a peak). If there is none, fail with NotFound.",
      [([1, 3, 2],), ([5],), ([],), ([1, 2, 3],), ([3, 2, 1],), ([2, 2, 2],), ([1, 2, 2, 1],), ([1, 5, 1, 6, 1],)])
def _find_peak(xs):
    n = len(xs)
    for i in range(n):
        if (i == 0 or xs[i] > xs[i - 1]) and (i == n - 1 or xs[i] > xs[i + 1]):
            return ok(i)
    return err("NotFound")


@task("remove_value", [("xs", "list<i64>"), ("v", "i64")], "list<i64>", [],
      "Return xs without any element equal to v, keeping the order of the rest.",
      [([1, 2, 1, 3], 1), ([], 0), ([5, 5], 5), ([1, 2], 3), ([I64_MIN, 0], I64_MIN)])
def _remove_value(xs, v):
    return ok([x for x in xs if x != v])


@task("search_sorted", [("xs", "list<i64>"), ("target", "i64")], "u64", ["NotFound"],
      "xs is sorted in ascending order and may contain repeats. Return the first position of target, or fail with "
      "NotFound. Must handle 20000 elements quickly.",
      [([1, 3, 5, 7], 5), ([1, 3, 5, 7], 4), ([], 1), ([2, 2, 2, 3], 2), ([I64_MIN, I64_MAX], I64_MAX),
       (list(range(0, 60000, 3)), 59997), (list(range(0, 60000, 3)), 1)])
def _search_sorted(xs, target):
    import bisect
    i = bisect.bisect_left(xs, target)
    return ok(i) if i < len(xs) and xs[i] == target else err("NotFound")


@task("majority_element", [("xs", "list<i32>")], "i32", ["NoMajority"],
      "Return the value that occurs in more than half of the positions of xs. If there is none (including for an "
      "empty list), fail with NoMajority.",
      [([3, 3, 4],), ([1, 2],), ([],), ([7],), ([2, 2, 1, 1],), ([5, 1, 5, 2, 5],), ([I32_MIN, I32_MIN, 0],)])
def _majority_element(xs):
    for v in set(xs):
        if xs.count(v) * 2 > len(xs):
            return ok(v)
    return err("NoMajority")


# ---------------------------------------------------------------- strings (batch 2)
ASCII_LOWER = "abcdefghijklmnopqrstuvwxyz"


@task("capitalize_words", [("s", "str")], "str", [],
      'Words in s are separated by single spaces. Return s with the first character of every word in upper case '
      '(Unicode) and everything else unchanged ("hello wORLD" becomes "Hello WORLD"). Empty words stay empty.',
      [("",), ("hello wORLD",), ("a",), ("élan vital",), ("مرحبا world",), ("x  y",), (" lead",)])
def _capitalize_words(s):
    return ok(" ".join(w[:1].upper() + w[1:] for w in s.split(" ")))


@task("is_text_palindrome", [("s", "str")], "bool", [],
      "Return true if s reads the same forwards and backwards after removing every character that is not an ASCII "
      "letter or digit and ignoring the case of ASCII letters (\"A man, a plan, a canal: Panama\" is a palindrome).",
      [("",), ("A man, a plan, a canal: Panama",), ("race a car",), ("No 'x' in Nixon",), ("ab2a",), ("éa?a",),
       ("12321",)])
def _is_text_palindrome(s):
    t = [c.lower() for c in s if c.isascii() and c.isalnum()]
    return ok(t == t[::-1])


@task("run_length_encode", [("s", "str")], "str", [],
      'Replace each run of the same character by the run length followed by the character ("aaabcc" becomes '
      '"3a1b2c"). Characters are Unicode code points; the empty string stays empty.',
      [("",), ("aaabcc",), ("a",), ("abc",), ("ééé ع",), ("z" * 12,)])
def _run_length_encode(s):
    out, i = "", 0
    while i < len(s):
        j = i
        while j < len(s) and s[j] == s[i]:
            j += 1
        out += str(j - i) + s[i]
        i = j
    return ok(out)


@task("run_length_decode", [("s", "str")], "str", ["InvalidFormat", "TooLong"],
      'Decode text written as count-character pairs: "3a1b2c" becomes "aaabcc". Each count is a decimal number of '
      "at least 1 without leading zeros, followed by exactly one character that is not an ASCII digit. The empty "
      "string decodes to the empty string. If s is not in this form, fail with InvalidFormat; otherwise, if the "
      "result would be longer than 10000 characters, fail with TooLong.",
      [("",), ("3a1b2c",), ("12z",), ("1é2ع",), ("a",), ("3",), ("03a",), ("0a",), ("3ab",), ("10001x",),
       ("5000a5000b",), ("5000a5001b",), ("99999999999999999999999a",), ("99999999999999999999999a1",)])
def _run_length_decode(s):
    import re
    if not re.fullmatch(r"(?:[1-9][0-9]*[^0-9])*", s):
        return err("InvalidFormat")
    pairs = re.findall(r"([1-9][0-9]*)([^0-9])", s)
    if sum(int(n) for n, _ in pairs) > 10000:
        return err("TooLong")
    return ok("".join(c * int(n) for n, c in pairs))


@task("caesar_shift", [("s", "str"), ("k", "i64")], "str", [],
      "Shift every ASCII letter of s by k places in the alphabet, wrapping around and keeping its case (k may be "
      "negative or huge: shifting \"z\" by 1 gives \"a\", \"A\" by -1 gives \"Z\"). Other characters are unchanged.",
      [("abc", 1), ("xyz", 3), ("Hello, World!", 13), ("A", -1), ("abc", 26), ("abc", I64_MAX), ("abc", I64_MIN),
       ("é1", 5), ("", 7)])
def _caesar_shift(s, k):
    out = ""
    for c in s:
        if c in ASCII_LOWER:
            out += ASCII_LOWER[(ASCII_LOWER.index(c) + k) % 26]
        elif c in ASCII_LOWER.upper():
            out += ASCII_LOWER.upper()[(ASCII_LOWER.upper().index(c) + k) % 26]
        else:
            out += c
    return ok(out)


@task("count_vowels", [("s", "str")], "u64", [],
      "Return how many characters of s are the vowels a, e, i, o or u, in lower or upper case (other letters, such "
      "as é or y, do not count).",
      [("",), ("hello",), ("AEIOU aeiou",), ("rhythm",), ("éa",), ("Queue",)])
def _count_vowels(s):
    return ok(sum(1 for c in s if c in "aeiouAEIOU"))


@task("longest_word", [("s", "str")], "str", [],
      "Words are the non-empty pieces of s between spaces. Return the longest word (counting Unicode characters); "
      "on a tie, the first one. Return the empty string if s has no words.",
      [("",), ("   ",), ("a bb ccc dd",), ("tie tie2 tie3",), ("same size",), ("مرحبا hi",), ("  x  ",)])
def _longest_word(s):
    best = ""
    for w in s.split(" "):
        if len(w) > len(best):
            best = w
    return ok(best)


@task("balanced_brackets", [("s", "str")], "bool", [],
      "Return true if the brackets (), [] and {} in s are balanced and properly nested. Other characters are ignored.",
      [("",), ("()",), ("([]{})",), ("(]",), ("((",), ("))",), ("a(b[c]d)e",), ("([)]",), ("{[()()]}x}",)])
def _balanced_brackets(s):
    stack, pairs = [], {")": "(", "]": "[", "}": "{"}
    for c in s:
        if c in "([{":
            stack.append(c)
        elif c in pairs:
            if not stack or stack.pop() != pairs[c]:
                return ok(False)
    return ok(not stack)


@task("word_count", [("s", "str")], "u64", [],
      "Return the number of words in s, where a word is a maximal run of characters other than the space character.",
      [("",), ("   ",), ("one",), ("two  words",), (" lead and trail ",), ("tab\there",), ("مرحبا بالعالم",)])
def _word_count(s):
    return ok(len([w for w in s.split(" ") if w]))


@task("most_common_char", [("s", "str")], "str", ["EmptyString"],
      "Return the character that occurs most often in s; on a tie, the one with the smallest Unicode code point. "
      "The empty string fails with EmptyString.",
      [("",), ("banana",), ("abc",), ("aabb",), ("éée",), ("  x",), ("ع ع",)])
def _most_common_char(s):
    if not s:
        return err("EmptyString")
    from collections import Counter
    c = Counter(s)
    best = max(c.values())
    return ok(min(ch for ch, n in c.items() if n == best))


@task("snake_to_camel", [("s", "str")], "str", ["InvalidName"],
      'Convert a snake_case name to camelCase ("hello_world_2" becomes "helloWorld2"). s must be one or more '
      "non-empty parts made of the characters a-z and 0-9, separated by single underscores; otherwise fail with "
      "InvalidName. Every part after the first starts with its first character in upper case (digits do not change).",
      [("hello_world_2",), ("x",), ("a_b_c",), ("item_2nd",), ("",), ("_a",), ("a_",), ("a__b",), ("Hello",),
       ("a-b",), ("é",)])
def _snake_to_camel(s):
    parts = s.split("_")
    if any(not p or any(c not in ASCII_LOWER + "0123456789" for c in p) for p in parts):
        return err("InvalidName")
    return ok(parts[0] + "".join(p[0].upper() + p[1:] for p in parts[1:]))


@task("camel_to_snake", [("s", "str")], "str", [],
      'Convert camelCase to snake_case: put "_" before every ASCII upper-case letter that is not the first '
      'character, and write every ASCII upper-case letter in lower case ("helloWorld" becomes "hello_world", '
      '"HTTPServer" becomes "h_t_t_p_server"). Other characters are unchanged.',
      [("",), ("helloWorld",), ("HTTPServer",), ("already_snake",), ("A",), ("aB1C",), ("éÉa",)])
def _camel_to_snake(s):
    out = ""
    for i, c in enumerate(s):
        if "A" <= c <= "Z":
            out += ("_" if i > 0 else "") + c.lower()
        else:
            out += c
    return ok(out)


@task("is_isogram", [("s", "str")], "bool", [],
      "Return true if no ASCII letter occurs more than once in s, ignoring case. All other characters are ignored.",
      [("",), ("lumberjacks",), ("isograms",), ("Alpha",), ("six-year-old",), ("ééé",), ("aA",)])
def _is_isogram(s):
    letters = [c.lower() for c in s if c.isascii() and c.isalpha()]
    return ok(len(letters) == len(set(letters)))


@task("reverse_string", [("s", "str")], "str", [],
      "Return s with its characters (Unicode code points) in reverse order.",
      [("",), ("abc",), ("a",), ("مرحبا",), ("héllo wörld",)])
def _reverse_string(s):
    return ok(s[::-1])


@task("collapse_spaces", [("s", "str")], "str", [],
      "Return s with leading and trailing spaces removed and every run of spaces inside it replaced by one space. "
      "Only the space character counts as a space.",
      [("",), ("   ",), ("a  b   c",), ("  lead",), ("trail  ",), ("tab\t\tkept",), (" x ",)])
def _collapse_spaces(s):
    return ok(" ".join(w for w in s.split(" ") if w))


@task("count_occurrences", [("s", "str"), ("part", "str")], "u64", ["EmptyPattern"],
      "Return how many times part occurs in s, counting non-overlapping occurrences from left to right (\"aa\" "
      "occurs twice in \"aaaa\" and once in \"aaa\"). An empty part fails with EmptyPattern.",
      [("aaaa", "aa"), ("aaa", "aa"), ("banana", "an"), ("abc", "d"), ("", "a"), ("abc", ""), ("ééé", "é"),
       ("ab", "abc")])
def _count_occurrences(s, part):
    if not part:
        return err("EmptyPattern")
    return ok(s.count(part))


@task("sum_for_key", [("s", "str"), ("key", "str")], "i64", ["InvalidFormat", "Overflow"],
      'Entries in s are "name=value" separated by ";" (the empty string has no entries). A name is non-empty and '
      'contains neither "=" nor ";"; a value is an optional "-" followed by one or more decimal digits. Return the '
      "sum of the values of the entries whose name equals key (0 if there are none). Check the entries from left "
      "to right: the first malformed entry fails with InvalidFormat, and a value outside i64, or a running sum of "
      "the matching values outside i64, fails with Overflow.",
      [("a=1;b=2;a=3", "a"), ("", "a"), ("a=1", "b"), ("a=1;;b=2", "a"), ("=1", "a"), ("a=", "a"), ("a=1=2", "a"),
       ("a=+1", "a"), ("a=-5;a=2", "a"), ("a=9223372036854775807;a=1", "a"), ("b=99999999999999999999", "a"),
       ("a=9223372036854775807;b=1", "a"), ("x=1;bad", "x"), ("a=-9223372036854775808", "a")])
def _sum_for_key(s, key):
    total = 0
    if s == "":
        return ok(0)
    for entry in s.split(";"):
        name, eq, value = entry.partition("=")
        digits = value[1:] if value.startswith("-") else value
        if not name or not eq or not digits or not all("0" <= c <= "9" for c in digits):
            return err("InvalidFormat")
        v = int(value)
        if not fits(v, "i64"):
            return err("Overflow")
        if name == key:
            total += v
            if not fits(total, "i64"):
                return err("Overflow")
    return ok(total)


@task("format_thousands", [("n", "i64")], "str", [],
      'Return n in decimal with a comma between every group of three digits, counted from the right '
      '("1,234,567", "-1,000", "999").',
      [(0,), (999,), (1000,), (-1000,), (1_234_567,), (I64_MAX,), (I64_MIN,), (-12,)])
def _format_thousands(n):
    return ok(f"{n:,}")


@task("hamming_distance", [("a", "str"), ("b", "str")], "u64", ["LengthMismatch"],
      "Return at how many positions the characters (Unicode code points) of a and b differ. If a and b have "
      "different numbers of characters, fail with LengthMismatch.",
      [("karolin", "kathrin"), ("", ""), ("a", "b"), ("abc", "ab"), ("éa", "ea"), ("مرحبا", "مرحبا")])
def _hamming_distance(a, b):
    if len(a) != len(b):
        return err("LengthMismatch")
    return ok(sum(x != y for x, y in zip(a, b)))


@task("common_prefix", [("xs", "list<str>")], "str", [],
      "Return the longest string that every element of xs starts with, compared by Unicode characters. An empty "
      "list gives the empty string.",
      [([],), (["flower", "flow", "flight"],), (["dog", "car"],), (["same"],), (["ab", ""],), (["éa", "éb"],),
       (["prefix", "prefixed", "pre"],)])
def _common_prefix(xs):
    if not xs:
        return ok("")
    p = xs[0]
    for x in xs[1:]:
        while not x.startswith(p):
            p = p[:-1]
    return ok(p)


@task("sort_words", [("xs", "list<str>")], "list<str>", [],
      "Return xs sorted in ascending order, comparing strings character by character by Unicode code point (so "
      "upper-case ASCII letters come before lower-case ones, and a prefix comes before longer strings).",
      [([],), (["pear", "apple", "fig"],), (["b", "B", "a", "A"],), (["ab", "a", "abc"],), (["é", "z", "e"],),
       (["x", "x"],)])
def _sort_words(xs):
    return ok(sorted(xs))


@task("word_lengths", [("xs", "list<str>")], "list<u64>", [],
      "Return the number of Unicode characters of each string in xs.",
      [([],), (["a", "bb", ""],), (["مرحبا", "héllo"],)])
def _word_lengths(xs):
    return ok([len(x) for x in xs])


@task("join_nonempty", [("xs", "list<str>"), ("sep", "str")], "str", [],
      "Return the non-empty strings of xs joined with sep between them (empty strings are skipped).",
      [([], ","), (["a", "", "b"], ", "), (["", ""], "-"), (["x"], ""), (["a", "b", "c"], "")])
def _join_nonempty(xs, sep):
    return ok(sep.join(x for x in xs if x))


@task("filter_prefix", [("xs", "list<str>"), ("prefix", "str")], "list<str>", [],
      "Return the strings of xs that start with prefix, in their original order (every string starts with the "
      "empty prefix).",
      [([], "a"), (["apple", "banana", "apricot"], "ap"), (["a", "b"], ""), (["ab", "a"], "ab"), (["éa", "e"], "é")])
def _filter_prefix(xs, prefix):
    return ok([x for x in xs if x.startswith(prefix)])


@task("count_distinct_words", [("s", "str")], "u64", [],
      "Words are the non-empty pieces of s between spaces. Return how many different words s has, ignoring case "
      "(Unicode lower case).",
      [("",), ("a A a",), ("the cat the dog",), ("Élan élan",), ("مرحبا مرحبا",), ("  x  y ",)])
def _count_distinct_words(s):
    return ok(len({w.lower() for w in s.split(" ") if w}))


if __name__ == "__main__":
    out = Path(__file__).with_name("tasks.json")
    # One line per test keeps the file small and its diffs readable.
    def dump(task):
        head = {k: v for k, v in task.items() if k != "tests"}
        lines = [json.dumps(t, ensure_ascii=False, separators=(",", ":")) for t in task["tests"]]
        text = json.dumps(head, indent=1, ensure_ascii=False)[:-2]
        return text + ',\n "tests": [\n  ' + ",\n  ".join(lines) + "\n ]\n}"
    body = ",\n".join(dump(t) for t in TASKS)
    out.write_text('{"version": 1, "tasks": [\n' + body + "\n]}\n")
    print(f"wrote {len(TASKS)} tasks, {sum(len(t['tests']) for t in TASKS)} tests to {out}")
