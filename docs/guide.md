# The IRQ Language Guide

> **Version:** IRQ 0.9 · **Audience:** programmers learning IRQ, and AI models that write it.
> **Status:** complete description of the language as implemented today. The normative,
> condensed reference is [`spec.md`](spec.md); the reference interpreter
> (`crates/irq-interp`) defines exact behaviour. Every complete program in this guide is
> compiled by the test suite, so the examples cannot drift from the compiler.

---

## Contents

1. [What IRQ is](#1-what-irq-is)
2. [Install and first program](#2-install-and-first-program)
3. [Layout of a source file](#3-layout-of-a-source-file)
4. [Types and values](#4-types-and-values)
5. [Variables and assignment](#5-variables-and-assignment)
6. [Expressions and operators](#6-expressions-and-operators)
7. [Integer arithmetic: checked by default](#7-integer-arithmetic-checked-by-default)
8. [Control flow](#8-control-flow)
9. [Functions](#9-functions)
10. [Errors: declared, explicit, never silent](#10-errors-declared-explicit-never-silent)
11. [Contracts](#11-contracts)
12. [Lists and maps](#12-lists-and-maps)
13. [Strings and JSON](#13-strings-and-json)
14. [Structs and enums](#14-structs-and-enums)
15. [Modules and projects](#15-modules-and-projects)
16. [Files and capabilities](#16-files-and-capabilities)
17. [Built-in function reference](#17-built-in-function-reference)
18. [Static verification with `irq verify`](#18-static-verification-with-irq-verify)
19. [Toolchain reference](#19-toolchain-reference)
20. [Diagnostics](#20-diagnostics)
21. [Common mistakes](#21-common-mistakes)
22. [Cookbook](#22-cookbook)
23. [Rules for AI code generators](#23-rules-for-ai-code-generators)
24. [Limits and what does not exist](#24-limits-and-what-does-not-exist)
25. [Quick reference card](#25-quick-reference-card)

---

## 1. What IRQ is

IRQ is a small, statically typed programming language designed so that code written by AI
models (and by people) is **easy to check and hard to get silently wrong**. The compiler is
written in Rust, and IRQ programs compile to Rust and then to native code. They can also run
on a reference interpreter that needs no Rust toolchain.

The design follows a few rules:

| Principle | What it means in practice |
| --- | --- |
| **One way to write it** | One loop per purpose, one error mechanism, one canonical format (`irq fmt`). Fewer choices mean fewer mistakes. |
| **Nothing implicit** | Every `let` has a type. Integers never convert silently. A call that can fail cannot be used as if it cannot. |
| **Failures are visible** | Overflow, division by zero, out-of-bounds and contract violations stop the program (a *trap*) instead of returning garbage. Expected failures are part of the function's type. |
| **Values, not references** | Assigning or passing a list, string or struct copies it. There is no aliasing, no `null`, no pointer. |
| **No ambient authority** | A function can only touch files through a directory capability it was handed, and must declare that it reads or writes. |
| **Machine-readable tools** | Every command prints JSON with stable error codes and exact source spans, and many errors carry a machine-applicable fix. |

A taste of IRQ:

```irq
mod taste

pub fn parse_digit(code: u32) -> u32 | err(NotADigit)
  body:
    if code >= 48 and code <= 57:
      return ok(code - 48)
    return err(NotADigit)

pub fn clamp(value: i64, low: i64, high: i64) -> i64
  requires: low <= high
  ensures: result >= low and result <= high
  body:
    if value < low:
      return low
    else if value > high:
      return high
    return value
```

---

## 2. Install and first program

### Requirements

- **Rust 1.88 or newer** (`rustup` from <https://rustup.rs>). Needed to build the compiler,
  and by `irq run` / `irq build`, which compile your program with `rustc`.
- **Optional:** [Z3](https://github.com/Z3Prover/z3) on `PATH` (or `IRQ_Z3=/path/to/z3`) for
  `irq verify`.
- **Optional:** Python 3 for the benchmark in `bench/`.

### Install the `irq` command

```sh
git clone https://github.com/5jad/irq-code.git
cd irq-code
cargo install --locked --path crates/irq-cli   # puts `irq` in ~/.cargo/bin
irq prompt | head -3                           # sanity check
```

Without installing, use `cargo run -q -p irq -- <command> ...` from the repository.

### Hello, IRQ

Create `hello.irq`:

```irq
mod hello

pub fn greet(name: str) -> str
  body:
    return "Hello, " + name + "!"

pub fn add(a: i64, b: i64) -> i64
  body:
    return a + b
```

Then:

```sh
irq check hello.irq            # type-check; prints {"status":"ok",...}
irq run hello.irq greet World  # {"status":"ok","value":"Hello, World!"}
irq run hello.irq add 40 2     # {"status":"ok","value":42}
irq interpret hello.irq add 40 2   # same result, no rustc needed
irq fmt hello.irq              # prints the canonical formatting
```

There is no `main`: you choose which function to run, and its arguments come from the
command line. The result is always one line of JSON (see [§19](#19-toolchain-reference)).

---

## 3. Layout of a source file

```text
mod <module_name>
use <other_module>             # zero or more, right after `mod`

[pub] struct <Name>            # structs and functions, in any order
  <field>: <Type>

[pub] fn <name>(<param>: <Type>, ...) -> <ReturnType> [| err(<Error>, ...)]
  reads: none | clock, env, fs, io   # optional; any of these, separated by ", "
  writes: none | fs, io              # optional
  requires: <bool expression>  # optional, default true
  ensures: <bool expression>   # optional, default true
  body:                        # required
    <statements>
```

### Rules that the parser enforces

- **First line:** `mod name`, and the name must match how other modules `use` it.
- **Order:** structs and functions may appear in any order and may refer to each other
  regardless of order (a function may call one defined later).
- **Sections:** optional sections must appear in this order: `reads`, `writes`, `requires`,
  `ensures`, then the required `body:`. Each section appears at most once.
- **Indentation is spaces only** (a tab is an error):
  - section lines (`body:`, `requires:` ...) are indented **2** spaces;
  - statements of the body are indented **4** spaces;
  - every nested block (`if`, `while`, `for`, `match` arm) adds **2** more spaces;
  - struct fields are indented **2** spaces.
- **Comments** are whole lines starting with `#` (at any indentation). A comment after code
  on the same line is an error.
- **Blank lines** are allowed anywhere.
- **Names** are ASCII: a letter or `_`, then letters, digits or `_`. Names are case-sensitive.
  By convention functions and variables are `snake_case`; structs, enums, variants and error
  names are `PascalCase`.
- **Reserved words** cannot be names: `and as body bool break const continue dec else enum
  ensures err errdef f64 false fn for i32 i64 if in let match mod mut none not null ok old opt
  or parallel pass pub reads requires Result return some str struct test true try type u32
  u64 use while writes` (the list is `RESERVED_WORDS` in `crates/irq-ast`). Also avoid naming
  things `list`, `map`, `Dir`, `result`, `fs`, or a built-in function name.
  **Field names** of structs and enum variants are the exception: any name, reserved words
  included, so JSON names fit (`body: str`, then `m.body` and `Message(body: ...)`).
- **Required spaces:** after every comma, after `:` in parameters and fields, around `and` /
  `or`, around `->` and `|` in signatures. `irq fmt` produces the canonical spacing.
- **Files** are UTF-8 with LF (or CRLF) line endings, at most 1 MiB and 100,000 tokens.

---

## 4. Types and values

| Type | Values | Notes |
| --- | --- | --- |
| `i32` | −2,147,483,648 … 2,147,483,647 | signed 32-bit |
| `i64` | −9,223,372,036,854,775,808 … 9,223,372,036,854,775,807 | signed 64-bit |
| `u32` | 0 … 4,294,967,295 | unsigned 32-bit |
| `u64` | 0 … 18,446,744,073,709,551,615 | unsigned 64-bit; also the type of lengths and positions |
| `dec` | ±100,000,000,000,000,000,000 with 6 decimals | exact decimals for money and rates ([below](#exact-decimals-dec)) |
| `bool` | `true`, `false` | |
| `str` | Unicode text | length and positions count characters (code points), not bytes |
| `()` | the single value `()` | "nothing"; the result of an action |
| `list<T>` | `[a, b, c]` | `T` is any type except `()` and `Dir`; lists nest: `list<list<i64>>` |
| `S` / `m.S` | `S(field: value, ...)` | a struct you define, or one exported by module `m` |
| `E` / `m.E` | `Variant`, `Variant(field: value, ...)` | an enum you define: one of several variants ([§14](#14-structs-and-enums)) |
| `map<K, V>` | `{}`, `{"a": 1}` | values by key, ordered by key ([§12](#12-lists-and-maps)) |
| `opt<T>` | `some(value)`, `none` | a value that may be missing; read it with `match` ([below](#optional-values-optt)) |
| `Dir` | — | a directory capability; only the host can create one ([§16](#16-files-and-capabilities)) |

`f64` holds measurements ([below](#floating-point-f64)); money is `dec`. There are **no** chars, tuples, references or `null`. Use the patterns in [§22](#22-cookbook) instead.

### Value semantics

Every value is copied on assignment and when passed to a function. Changing a copy never
changes the original:

```irq
mod values

pub fn copies_are_independent() -> bool
  body:
    let a: list<i64> = [1, 2, 3]
    let mut b: list<i64> = a
    b = push(b, 4)
    return len(a) == 3 and len(b) == 4
```

The compiler optimises the common patterns (`xs = push(xs, v)`, `xs = try set(xs, i, v)`)
into in-place updates, so value semantics does not mean slow loops.

### Literals

| Kind | Examples | Notes |
| --- | --- | --- |
| integer | `0`, `42`, `-7`, `18446744073709551615` | decimal only: no `0x`, no `_` separators, no suffixes |
| decimal | `0.5`, `19.99`, `-0.000001` | a `dec`; digits on both sides of `.`, at most 6 after it |
| bool | `true`, `false` | |
| string | `"hello"`, `"line\n"`, `"say \"hi\""` | escapes: `\n` `\t` `\r` `\"` `\\` only |
| unit | `()` | |
| list | `[1, 2, 3]`, `[]`, `[[1], []]` | element type comes from context |
| struct | `Point(x: 1, y: 2)` | every field, by name, in any order |

**Integer literals take their type from context.** In `let x: u64 = 5`, the `5` is a `u64`.
In `a + 1` where `a: i32`, the `1` is an `i32`. With no context a literal is `i32`. A literal
that does not fit its type is a compile-time error:

```text
let x: u64 = -1      # error E0204: constant value `-1` is outside the range of `u64`
```

An empty list needs a declared type: `let mut xs: list<str> = []`.

### Converting integers

There are no implicit conversions, not even from `i32` to `i64`. Convert explicitly:

| Function | Always succeeds when converting from | Otherwise |
| --- | --- | --- |
| `to_i64(x)` | `i32`, `u32`, `i64` | can fail with `Overflow` (from `u64`) |
| `to_u64(x)` | `u32`, `u64` | can fail with `Overflow` (from a signed type) |
| `to_i32(x)` | `i32` | can fail with `Overflow` |
| `to_u32(x)` | `u32` | can fail with `Overflow` |

A conversion that can lose data is a *fallible call*: it must be used with `try` or `match`
([§10](#10-errors-declared-explicit-never-silent)). The compiler tells you which:

```text
return to_i64(n)     # n: u64 → error E0204: `to_i64` can lose data here and fail with
                     # Overflow; handle it with `try to_i64(...)` or `match`
```

`to_str(x)` turns an integer, `bool`, `dec` or `str` into text.

### Exact decimals: `dec`

`dec` is for money, prices and rates: `0.1 + 0.2 == 0.3` holds. A `dec` keeps exactly 6
decimal places, up to 10^20 either way. `+`, `-` and comparisons are exact; `*` and `/`
round the 7th decimal half to even (banker's rounding). A result out of range traps with
`Overflow`, and `/` by zero with `DivisionByZero`, like integers. There is no `%`.

`dec` and the integer types never mix: write `price * to_dec(quantity)`. A decimal
literal is always a `dec` (`let rate: dec = 0.15`); an integer literal is not
(`let total: dec = 0.0`, not `0`).

| Function | Result | |
| --- | --- | --- |
| `to_dec(n)` | `dec` | any integer |
| `int_part(d)` | `i64` | the whole part, toward zero; fails with `Overflow` |
| `parse_dec(s)` | `dec` | `"12"`, `"-0.5"`: digits, at most 6 decimals; fails with `InvalidNumber` |
| `round_dec(d, places)` | `dec` | rounded half to even; `places` a literal 0 to 6 |
| `format_dec(d, places)` | `str` | rounded, with exactly that many decimals: `"12.50"` |
| `to_str(d)` | `str` | the shortest exact text: `"12.5"` |
| `abs(d)`, `min(a, b)`, `max(a, b)` | `dec` | |

```irq
mod money

pub struct Line
  price: dec
  quantity: i64

pub fn total(lines: list<Line>, tax_rate: dec) -> str
  body:
    let mut sum: dec = 0.0
    for line in lines:
      sum = sum + line.price * to_dec(line.quantity)
    let tax: dec = round_dec(sum * tax_rate, 2)
    return format_dec(sum + tax, 2)
```

In JSON a `dec` is a number (`19.99`), read exactly from its text. In an irq-web app a
`dec` can be a form, query or path value and a database column; it is stored as text
(`"19.99"`), so declare such columns `TEXT` and compare them in IRQ, not in SQL.

### Floating point: `f64`

`f64` is a 64-bit binary floating-point number, for measurements, statistics, geometry
and science: anything where a close answer is right and speed matters. Money stays
`dec`: in `f64`, `0.1 + 0.2` is `0.30000000000000004`.

An `f64` is **always finite**. A result past the range (about 1.8e308) traps with
`Overflow`, `/` by `0.0` traps with `DivisionByZero`, and there is no NaN and no infinity
to spread silently through later results. `-0.0` is `0.0`. There is no `%`.

A decimal literal takes `f64` from its context: `let g: f64 = 9.81`, `x * 2.0` with `x` an
`f64`. Without one it is a `dec`. A literal with an exponent is always an `f64`:
`1e-9`, `6.02e23`. An integer literal is never an `f64` (write `2.0`, not `2`), and `f64`
never mixes with integers or `dec`: write `to_f64(n) * x`.

| Function | Result | |
| --- | --- | --- |
| `to_f64(n)` | `f64` | the nearest `f64` to an integer or a `dec` |
| `to_i64(x)` (and `to_i32`, `to_u32`, `to_u64`) | the integer | toward zero; fails with `Overflow` out of range |
| `floor(x)`, `ceil(x)`, `trunc(x)`, `round(x)` | `f64` | `round` takes halves away from zero |
| `sqrt(x)` | `f64` | fails with `InvalidNumber` below zero |
| `ln(x)`, `log10(x)` | `f64` | fail with `InvalidNumber` at or below zero |
| `pow(x, y)` | `f64` | fails with `InvalidNumber` when the result is not a finite number |
| `exp(x)` | `f64` | traps with `Overflow` past the range |
| `sin(x)`, `cos(x)`, `tan(x)`, `atan2(y, x)` | `f64` | radians |
| `parse_f64(s)` | `f64` | `"2.5"`, `"-1e-9"`; fails with `InvalidNumber` (also for `"inf"` and `"NaN"`) |
| `format_f64(x, places)` | `str` | with exactly that many decimals (`places` a literal 0 to 17), never `"-0.00"` |
| `to_str(x)` | `str` | the shortest text that reads back as the same number: `"1.0"`, `"0.1"`, `"1e21"` |
| `abs(x)`, `min(a, b)`, `max(a, b)`, `sum(xs)`, `sort(xs)` | | as for other numbers |

```irq
mod science

pub fn stats(values: list<f64>) -> str | err(InvalidNumber)
  body:
    if len(values) < 2:
      return err(InvalidNumber)
    let n: f64 = to_f64(len(values))
    let mean: f64 = sum(values) / n
    let mut squares: f64 = 0.0
    for v in values:
      squares = squares + (v - mean) * (v - mean)
    let sd: f64 = try sqrt(squares / (n - 1.0))
    return ok(format_f64(mean, 3) + " ± " + format_f64(sd, 3))
```

`f64` is a number in JSON (`37.5`; `1e400` is refused), a form, query or path value, and a
database column. `f64` cannot be a map key. `irq verify` does not reason about `f64`. The
math functions come from the platform's library, so the last digit of `sin` or `exp` can
differ between operating systems; a compiled program and the interpreter on the same
machine agree. The full example is [`examples/science.irq`](../examples/science.irq).

### Optional values: `opt<T>`

A value that may be missing has type `opt<T>`: it is either `some(value)` or `none`. There is
no `null`, and an `opt<T>` cannot be used as a `T`. The only way to read it is a `match` with
two arms, `some(name):` first and then `none:`, so the missing case cannot be forgotten.

```irq
mod contacts

pub struct Contact
  name: str
  phone: opt<str>

pub fn find(names: list<str>, wanted: str) -> opt<u64>
  body:
    let mut i: u64 = 0
    for n in names:
      if n == wanted:
        return some(i)
      i = i + 1
    return none

pub fn describe(c: Contact) -> str
  body:
    match c.phone:
      some(p):
        return c.name + ": " + p
      none:
        return c.name + ": no phone"

pub fn demo() -> str
  body:
    let mut c: Contact = Contact(name: "Ada", phone: none)
    if find(["Ada", "Bob"], "Ada") != none:
      c.phone = some("0770")
    return describe(c)
```

`irq run contacts.irq demo` → `{"status":"ok","value":"Ada: 0770"}`.

- `T` is any type a list can hold (not `()`, `Dir` or another `opt`).
- `none` takes its type from context (`let x: opt<i64> = none`), like `[]`.
- `==` / `!=` compare optionals: `x == none` tests for a missing value.
- `irq run` prints `some(v)` as `v` and `none` as `null`.
- Use `opt<T>` when "no value" is normal. Use a declared error (`err(NotFound)`) when the
  caller should know why there is no value.

---

## 5. Variables and assignment

```text
let name: Type = expression        # immutable binding
let mut name: Type = expression    # mutable binding
name = expression                  # assignment (only to `let mut`)
name.field = expression            # field assignment (only on `let mut`)
name.a.b = expression              # nested field assignment
```

- **The type is always written.** `let x = 1` is an error (`E0100 let declaration requires
  an explicit type`).
- **No shadowing or redeclaration** anywhere in a function, even in different blocks:
  `let x` twice is ``E0201 name `x` is already defined in this function``. Choose a new name.
- **Parameters are immutable.** Copy into a `let mut` to change one.
- A variable declared inside a block (`if`, `while`, `for`, `match` arm) is visible only in
  that block.
- There are no compound operators: write `i = i + 1`, not `i += 1`.

### Constants

```irq
mod shop

const MAX_ITEMS: u64 = 20
pub const VAT: dec = 0.15

pub fn fits(items: list<str>) -> bool
  body:
    return len(items) <= MAX_ITEMS
```

A constant is declared at the top level with `const NAME: Type = value`, where the name is
`UPPER_SNAKE_CASE` and the value a literal: a number (optionally negative), text, `true`,
`false`, or a list of them. Use it by name; another module that `use`s this one reads a
`pub const` as `shop.VAT`. A variable or parameter may not have a constant's name.

---

## 6. Expressions and operators

### Precedence (lowest first)

| Level | Operators | Associativity / notes |
| --- | --- | --- |
| 1 | `or` | left; short-circuit |
| 2 | `and` | left; short-circuit |
| 3 | `==` `!=` `<` `<=` `>` `>=` | **not chainable**: `a < b < c` is an error; write `a < b and b < c` |
| 4 | `+` `-` | left |
| 5 | `*` `/` `%` | left |
| 6 | `not`, unary `-`, `try` | prefix |
| 7 | `f(args)`, `m.f(args)`, `x.field` | postfix |

Use parentheses whenever it helps readability: `(a + b) * c`, `not (x == y)`.

### Operator rules

- Logical operators are **words**: `and`, `or`, `not`. (`&&`, `||`, `!` do not exist.)
- Arithmetic needs **both operands of the same integer type**. `i64 + u64` is an error;
  convert one side first.
- `+` also joins two strings: `"a" + "b"`. It never joins a string and a number; use
  `to_str(n)`.
- `==` and `!=` work on every type except `Dir` (integers, bools, strings, lists, structs;
  lists and structs compare element by element / field by field).
- `<` `<=` `>` `>=` work on integers of the same type and on strings.
- Conditions of `if` / `while` must be `bool`: `if n:` is an error; write `if n != 0:`.
- There is no ternary operator and no `if`-expression. Use an `if` statement with two
  `return`s or two assignments.

---

## 7. Integer arithmetic: checked by default

| Operation | Rule |
| --- | --- |
| `+ - *`, unary `-` | the result must fit the type, otherwise **trap `Overflow`** |
| `/` | truncates toward zero (`-7 / 2 == -3`); division by zero **traps `DivisionByZero`** |
| `%` | remainder has the sign of the left operand (`-7 % 2 == -1`) |
| `MIN / -1`, `MIN % -1` | **trap `Overflow`** |

A **trap** stops the whole program immediately with a JSON report such as
`{"status":"trap","trap":"Overflow"}` (exit code 3). It cannot be caught. That is deliberate:
silent wrap-around is a classic source of bugs, and a trap is loud and easy to find.

If a constant expression is known to fail, the compiler rejects the program: `1 / 0`, or
`return 2147483647 + 1` in an `i32` function (``E0204 constant value `2147483648` is outside
the range of `i32` ``).

### When overflow is an expected outcome

Use the checked built-ins, which return an error instead of trapping. Both operands must have
the same integer type:

| Function | Fails with |
| --- | --- |
| `checked_add(a, b)`, `checked_sub(a, b)`, `checked_mul(a, b)` | `Overflow` |
| `checked_div(a, b)`, `checked_rem(a, b)` | `DivisionByZero`, `Overflow` |

```irq
mod factorial

pub fn factorial(n: u64) -> u64 | err(Overflow)
  body:
    let mut acc: u64 = 1
    let mut i: u64 = 2
    while i <= n:
      acc = try checked_mul(acc, i)
      i = i + 1
    return ok(acc)
```

`irq run factorial.irq factorial 20` prints `{"status":"ok","value":2432902008176640000}`;
`factorial 21` prints `{"status":"err","error":"Overflow"}` (exit code 1): a handled error,
not a crash.

---

## 8. Control flow

### `if` / `else if` / `else`

```text
if condition:
  ...
else if other_condition:
  ...
else:
  ...
```

`else if` and `else` are optional. The blocks are indented 2 spaces deeper than the `if`.

### `while`

```text
while condition:
  ...
```

### `for`

```text
for item in some_list:
  ...
```

`for` walks over a **snapshot** of the list: changing the list inside the loop does not affect
the iteration. To loop over the characters of a string, use `for ch in split(s, ""):`. To
loop over numbers, use `while`:

```text
let mut i: u64 = 0
while i < n:
  ...
  i = i + 1
```

### `break` and `continue`

Both are allowed only inside `while` / `for`, and each must be the **last statement of its
block** (put it inside an `if` when it is conditional).

### Return rules

- `return` must be the **last statement of its block**.
- **Every path through a function must end in `return`.** The compiler checks this
  (`E0207`).
- An `if` without `else` does not prove a return, and neither does a loop. Always end the
  function with a `return` after them:

```irq
mod search

pub fn position_of(xs: list<i64>, target: i64) -> i64
  body:
    let mut i: i64 = 0
    for x in xs:
      if x == target:
        return i
      i = i + 1
    return -1
```

### `match`

`match` has three forms: on the outcome of a call that can fail (arms `ok(v):` and `err(e):`,
[§10](#10-errors-declared-explicit-never-silent)), on an enum value (one arm per variant,
[§14](#14-structs-and-enums)), and on an `opt<T>` (arms `some(v):` and `none:`,
[§4](#optional-values-optt)).

An arm that does nothing is the one line `pass`:

```text
match index_of(email, "@"):
  some(at):
    parts = push(parts, slice(email, 0, at))
  none:
    pass
```

#### A `match` that gives a value

`let x: T = match e:`, `x = match e:` and `return match e:` take one value from each arm,
written `Pattern: value` on one line:

```irq
mod labels

pub enum Status
  Active
  Banned(reason: str)

fn half(n: i64) -> i64 | err(Odd)
  body:
    if n % 2 != 0:
      return err(Odd)
    return ok(n / 2)

pub fn label(s: Status) -> str
  body:
    let text: str = match s:
      Active: "active"
      Banned(b): "banned: " + b.reason
    return text

pub fn halve_or_keep(n: i64) -> i64
  body:
    return match half(n):
      ok(h): h
      err(e): n
```

- The arms follow the rules of the `match` statement: every variant in declaration order,
  `some` then `none`, `ok` then `err`. Each value has the type of the target.
- An arm is one line. When an arm needs statements, use the `match` statement.
- With `let`, the name has no value until the `match` ends, so no arm may read it. It is as
  mutable as declared: `let x` cannot be assigned afterwards, `let mut x` can.

---

## 9. Functions

```text
[pub] fn name(param: Type, other: Type) -> ReturnType
  body:
    ...
```

- Parameters are immutable, so passing a value has value semantics: the callee can never
  change the caller's value. Compiled code lends lists, strings, maps and structs to the
  callee instead of copying them, so passing a large list costs the same as passing a
  number.
- The return type is required. Use `()` for a function that only performs an action and
  write `return ()`.
- Functions may call each other in any order, and may be **recursive**.
- `pub` makes a function visible to other modules ([§15](#15-modules-and-projects)). In a
  single file it does not matter, but marking the functions you intend to run as `pub` is
  good style.
- **Call statements:** a call may stand alone as a statement only if its result is `()`.
  Ignoring a meaningful result is an error (``E0203 the `bool` result of this call is unused``).
  For a fallible call returning `()`, write `try action(...)` as the statement.

```irq
mod recursion

pub fn gcd(a: u64, b: u64) -> u64
  body:
    if b == 0:
      return a
    return gcd(b, a % b)
```

`irq run recursion.irq gcd 84 36` → `{"status":"ok","value":12}`.

### Generic functions

A function can work on values of any type by naming **type parameters** after its name:

```irq
fn first<T>(xs: list<T>) -> opt<T>
  body:
    let mut i: u64 = 0
    while i < len(xs):
      return some(get(xs, i))
    return none

fn count_of<T>(xs: list<T>, wanted: T) -> u64
  body:
    let mut n: u64 = 0
    for x in xs:
      if x == wanted:
        n = n + 1
    return n
```

- Write `<T>` or `<T, U>` right after the name, without spaces except one after each
  comma. A type parameter starts with an uppercase letter, must not be the name of a type,
  and must appear in a parameter type or the return type.
- The body is checked **once**, without knowing what `T` is. A value of type `T` can be
  stored, passed, returned, put in a `list<T>`, `opt<T>` or `map<K, T>`, compared with
  `==`/`!=`, and given to `encode_json`. Anything else (arithmetic, `<`, fields, `match` on
  variants) is an error, because it would not work for every `T`, unless a constraint
  (below) allows it.
- **Calls decide `T` from their arguments:** `first(names)` with `names: list<str>` gives
  `opt<str>`. Arguments that take their type from context (`[]`, `none`, a number) do not
  decide it; they are checked once the other arguments have: in `count_of(xs, 3)`, `xs`
  makes `T = i64` and `3` becomes an `i64`. If no argument decides `T`, the expected type
  does (`let e: list<u64> = empty()`); otherwise the call is an error: store the result in
  a typed `let` or pass a variable.
- `T` stands for a value type: a number, `bool`, `str`, `dec`, `Html`, a struct, an enum, a
  list, a map or an `opt`; never `()`, `Dir` or another capability. A call that would make an
  `opt<opt<...>>` is an error.
- Not allowed: a type parameter as a map key, `decode_json` or a database query into a type
  that mentions `T` (they need the exact type: do them in the caller), and a generic `main`.
  `irq run`/`irq interpret` run only functions without type parameters; call a generic
  function from one.
- A `pub` generic function can be used from other modules like any other (`util.first(xs)`).
- Structs and enums can be generic too ([below](#generic-structs-struct-paget)).

#### Constraints: `T: Ordered` and `T: Number`

```irq
mod bounded

fn largest<T: Ordered>(xs: list<T>, fallback: T) -> T
  body:
    let mut best: T = fallback
    for x in xs:
      if x > best:
        best = x
    return best

fn total<T: Number>(xs: list<T>) -> T
  body:
    return sum(xs)
```

| Constraint | Also allows on a `T` | The call's `T` must be |
|---|---|---|
| `T: Ordered` | `<` `<=` `>` `>=`, `sort`, `min`, `max`, a `sort_by` key | an integer type, `dec` or `str` |
| `T: Number` | all of `Ordered`, and `+` `-` `*`, `sum` | an integer type or `dec` |

- These two are the only constraints; there are no traits to write.
- A `T` only mixes with another `T`: `x + 1` is an error, because `1` is not a `T`.
- `/` and `%` are not allowed on a `T: Number`: integers and `dec` divide differently.
- Overflow traps as it does for the concrete type: `total` of a `list<i32>` traps when the
  sum leaves `i32`.
- A function with `<U: Number>` may pass a `U` where `T: Ordered` or `T: Number` is needed;
  with `<U: Ordered>` it may not call `total`.

#### Generic structs: `struct Page<T>`

```irq
mod paging

pub struct Order
  id: u64

pub struct Page<T>
  items: list<T>
  number: u64
  more: bool

fn page_of<T>(xs: list<T>, number: u64) -> Page<T>
  body:
    return Page(items: xs, number: number, more: false)

pub fn first_page(orders: list<Order>) -> Page<Order>
  body:
    return page_of(orders, 0)

pub fn empty() -> Page<str>
  body:
    return Page(items: [], number: 0, more: false)
```

- A struct can take type parameters: `struct Pair<A, B>`. Each one is used by a field, and
  they take no constraints (put `T: Ordered` on the functions that need it).
- Name it with its types everywhere: `Page<Order>`, `list<Page<str>>`, `shop.Page<Order>`.
  A bare `Page` is an error.
- Building one finds `T` from its fields (`items: orders` makes `Page<Order>`) or, when the
  fields do not tell (`items: []`), from the expected type. A field of a `Page<Order>` has
  `Order` in place of `T`: `page.items` is a `list<Order>`.
- A generic struct is a value like any other: JSON, route answers (the OpenAPI schema is
  `Page_Order`), `==`. It cannot be a database row, and it cannot hold itself except
  through a list.

#### Generic enums: `enum Tree<T>`

```irq
mod trees

pub enum Tree<T>
  Leaf
  Node(value: T, children: list<Tree<T>>)

pub enum Either<A, B>
  Left(value: A)
  Right(value: B)

fn size<T>(t: Tree<T>) -> i64
  body:
    match t:
      Leaf:
        return 0
      Node(n):
        let mut total: i64 = 1
        for c in n.children:
          total = total + size(c)
        return total

pub fn sample(n: i64) -> Tree<i64>
  body:
    let leaf: Tree<i64> = Leaf
    return Node(value: n, children: [leaf, Leaf])

pub fn read(text: str) -> Either<str, i64>
  body:
    match parse_i64(text):
      ok(n):
        return Right(value: n)
      err(e):
        return Left(value: text)
```

- An enum takes type parameters like a struct: each is used by some variant's field, and
  none takes a constraint. Name it with its types: `Tree<i64>`, `trees.Either<str, i64>`.
- A variant finds `T` from its fields (`Node(value: n, ...)` with `n: i64`) or from the
  expected type: `Leaf`, `Right(value: 7)` and `[leaf, Leaf]` take it from the `let`, the
  return type, the list or the other side of `==`. With neither, it is an error:
  `match Leaf:` cannot tell what `T` is.
- In a `match` on a `Tree<i64>`, the `Node(n)` arm's `n.value` is an `i64`.
- JSON, `decode_json`, route answers (the OpenAPI schema of a `Tree<i64>` is `Tree_i64`) and `==` work as
  for any enum.

#### New types: `type Email = str`

```irq
mod people

pub type Email = str
  check: len(value) <= 254 and contains(value, "@")

pub type OrderId = u64
  check: value > 0

pub type Cents = i64

pub struct Customer
  id: OrderId
  email: Email

fn email_of(text: str) -> Email | err(InvalidValue)
  body:
    let e: Email = try Email(text)
    return ok(e)

fn total(a: Cents, b: Cents) -> Cents
  body:
    return Cents(a.value + b.value)
```

- `type Name = base` makes a new type over one of `i32`, `i64`, `u32`, `u64`, `bool`, `str`
  or `dec`. It does not mix with its base or with another new type: an `Email` is not a
  `str`, and a `str` is not an `Email`. A function that takes an `OrderId` cannot be given a
  `CustomerId` by mistake.
- Build one with its name: `Email(text)`. With a `check:` line the constructor runs the
  check on `value` and can fail with `InvalidValue` (handle it with `try` or `match`);
  without one it cannot fail.
- Read the inside with `.value` (`e.value` is a `str`). A new type has no other field, and
  its value cannot be changed in place: build a new one.
- New types over numbers and `str` can be compared with `<` and sorted.
- Every way in runs the check: JSON (`decode_json`, request bodies), forms, route paths and
  queries, and database rows. A bad email in a form answers `400` with `field: "email"`; a
  path whose id fails the check is a `404`. So a handler never sees an `Email` that is not
  one.
- In JSON, OpenAPI and the database, a new type is its base (`"a@b.c"`, `{"type":
  "string"}`, a text column). Pass `e.value` as a query parameter.

---

## 10. Errors: declared, explicit, never silent

IRQ distinguishes two kinds of failure:

| | **Declared error** | **Trap** |
| --- | --- | --- |
| Meaning | an expected outcome the caller must handle | a bug or violated assumption |
| Examples | `NotFound`, `InvalidNumber`, your own `NotADigit` | `Overflow` in `+`, `DivisionByZero` in `/`, `ContractViolation` |
| In the type | yes: `-> T | err(A, B)` | no |
| Can be handled | yes, with `try` or `match` | no; the program stops |

### Declaring errors

A function that can fail lists its error names after the return type:

```text
fn parse_port(text: str) -> u32 | err(InvalidNumber, OutOfRange)
```

Error names are identifiers you choose (`PascalCase` by convention). Inside such a function
**every** `return` is either `return ok(value)` or `return err(Name)` with a declared name.
For `-> () | err(...)`, success is `return ok(())`.

### Using a fallible call

A fallible call cannot be used as a plain value. You must choose one of two forms:

**1. `try` — propagate the error to your caller**

```text
let n: i64 = try parse_i64(text)
```

`try` gives the success value, or immediately returns the same error from the current
function. It is allowed only if the current function declares **every** error the callee can
produce.

**2. `match` — handle each outcome**

```text
match parse_i64(text):
  ok(n):
    return n
  err(e):
    return 0
```

Both arms are required, `ok` first. Inside `err(e):` you may re-raise with `return err(e)`,
provided the current function declares those errors. This form of `match` applies only to a
fallible call; the other form matches an enum value ([§14](#14-structs-and-enums)).

### A complete example

A first attempt that looks right but does not compile:

```text
mod ports

pub fn parse_port(text: str) -> u32 | err(InvalidNumber, OutOfRange)
  body:
    let n: i64 = try parse_i64(text)
    if n < 1 or n > 65535:
      return err(OutOfRange)
    return ok(try to_u32(n))
```

```text
E0204 `try` would propagate Overflow; add it to this function's `| err(...)` or use `match`
```

`to_u32` can fail with `Overflow`, and `parse_port` does not declare it, so `try` cannot pass
it on. The compiler catches this. Declare `Overflow` (or handle it with `match`):

```irq
mod ports_fixed

pub fn parse_port(text: str) -> u32 | err(InvalidNumber, OutOfRange, Overflow)
  body:
    let n: i64 = try parse_i64(text)
    if n < 1 or n > 65535:
      return err(OutOfRange)
    return ok(try to_u32(n))

pub fn port_or_default(text: str) -> u32
  body:
    match parse_port(text):
      ok(port):
        return port
      err(problem):
        return 8080
```

### Which error it was

The `e` of an `err(e)` arm can be matched by name, with one arm per error the call can
give, in the order its `| err(...)` lists them (no catch-all, like an enum):

```irq
mod sizes

fn check(n: i64) -> i64 | err(TooSmall, TooBig)
  body:
    if n < 0:
      return err(TooSmall)
    if n > 10:
      return err(TooBig)
    return ok(n)

pub fn describe(n: i64) -> str
  body:
    match check(n):
      ok(v):
        return "fine"
      err(e):
        match e:
          TooSmall:
            return "below zero"
          TooBig:
            return "above ten"
```

### Error messages

An error can carry a message for people, written after its name. `error_message(e)` reads
it in an `err(e)` arm (`""` when the error has none). The match still goes by name, and a
re-raised `err(e)` or a `try` keeps the message:

```irq
mod signup

fn check_name(name: str) -> str | err(InvalidName)
  body:
    if len(name) == 0:
      return err(InvalidName, "a name cannot be empty")
    return ok(name)

pub fn explain(name: str) -> str
  body:
    match check_name(name):
      ok(v):
        return v
      err(e):
        return error_message(e)
```

The message is any `str` expression. `irq run` prints it next to the name
(`{"status":"err","error":"InvalidName","message":"a name cannot be empty"}`), and a web
error response includes it. When a failure must carry details for code to read (which
field, how far off), return an enum whose variants hold them instead (see
[§14](#14-structs-and-enums)).

### Built-in error names

`Overflow`, `DivisionByZero`, `OutOfBounds`, `InvalidNumber`, `NotFound`, `Denied`,
`InvalidPath`, `InvalidData`, `IoError`, `InvalidTime`. You may use them in your own
functions too.

### Trap names

`Overflow`, `DivisionByZero`, `OutOfBounds` (only from a proven-in-bounds access that the
compiler generated, see [§12](#12-lists-and-maps)), `ContractViolation`, and, in the interpreter,
`StepLimit` (the program ran too long, recursed past 2000 calls, or built text past its
budget of 16 bytes a step or 256 MiB). `ContractViolation` cannot be declared as an error.

---

## 11. Contracts

Contracts state what a function expects and what it promises:

```irq
mod contracts

pub fn integer_sqrt(n: u64) -> u64
  requires: n <= 1000000000000
  ensures: result * result <= n
  body:
    let mut r: u64 = 0
    while (r + 1) * (r + 1) <= n:
      r = r + 1
    return r
```

- `requires:` is checked when the function is entered.
- `ensures:` is checked on every successful return; `result` names the returned value. It is
  **not** checked when the function returns `err(...)`.
- A failed contract is a trap `ContractViolation`: the caller passed bad input (`requires`)
  or the function has a bug (`ensures`).
- A contract is a `bool` expression that sees only the parameters (and `result`). It may call
  pure functions but cannot read or write files.
- `irq verify` can try to **prove** contracts before the program runs
  ([§18](#18-static-verification-with-irq-verify)).

Good contracts are short, precise, and state exactly what callers rely on:
`ensures: result == high - low` is more useful to a caller than `ensures: result >= 0`.

### Tests: `test` and `irq test`

A `test` sits in the same file as the code it checks. It has a name in quotes and a
`body:`, and may call `assert(condition)`:

```irq
mod shapes

pub struct Rect
  width: i64
  height: i64

pub fn area(r: Rect) -> i64
  body:
    return r.width * r.height

test "area of a 2x3 rectangle"
  body:
    assert(area(Rect(width: 2, height: 3)) == 6)

test "parsing rejects words"
  body:
    match parse_i64("x"):
      ok(n):
        assert(false)
      err(e):
        return ()
```

- `irq test file.irq` runs every test in the interpreter and prints JSON: `passed`,
  `failed`, and a `reason` for each failure (`an assert was false`, `trapped: Overflow`, or
  `returned err(Name)`). It exits with 1 if any test failed.
- A test is checked like a function with no parameters that returns `()`. It needs no
  final `return`, and has no other section.
- `assert` exists only in tests. In a function, use `requires`/`ensures` or return an
  error.
- Tests are never built: `irq build` and `irq emit-rust` leave them out.
- In an irq-web app, a test whose first line is `db: fresh` gets `db: Db`, a new database
  with the app's migrations ([web.md](web.md#tests)). `irq web test` runs it; plain
  `irq test` reports it as failed and says so.

---

## 12. Lists and maps

```text
let mut xs: list<i64> = []          # empty list: the type is required
xs = push(xs, 10)                   # append (in place)
let n: u64 = len(xs)                # length is u64
let first: i64 = try get(xs, 0)     # can fail with OutOfBounds
xs = try set(xs, 0, 99)             # replace an element; can fail with OutOfBounds
for x in xs:                        # iterate over a snapshot
  ...
let s: list<i64> = sort(xs)         # smallest first (integers, str or bool)
let r: list<i64> = reverse(xs)      # last first
```

- Positions are `u64` and start at `0`.
- `get` and `set` can fail with `OutOfBounds`, so they need `try` or `match`, **except** in
  the proven-safe loop below.
- `xs = push(xs, v)` and `xs = try set(xs, i, v)` (the same variable on both sides) update the
  list in place. Write them exactly in this form.
- Prefer `for x in xs:` when you do not need the position.

### Counting: `for i in range(a, b):`

`range(a, b)` counts from `a` up to `b`, without `b`. It is only the list of a `for` loop:
it is never built in memory, so `range(0, 1000000)` costs nothing until it runs.

```irq
mod ranges

pub fn weighted(xs: list<i64>) -> i64 | err(Overflow)
  body:
    let mut total: i64 = 0
    for i in range(0, len(xs)):
      let weight: i64 = try to_i64(i + 1)
      total = total + weight * get(xs, i)
    return ok(total)
```

- Both ends have one integer type. A literal takes the other end's type
  (`range(0, len(xs))` counts in `u64`); two literals count in `i64`.
- `a` and `b` are worked out once, before the first step. When `a >= b` the body never runs.
- The loop variable cannot be assigned.
- With `range(a, len(xs))`, `get(xs, i)` and `set(xs, i, v)` need **no** `try`, as long as
  the body never shortens `xs` (`xs = push(xs, v)` and `xs = set(xs, i, v)` keep the proof;
  any other `xs = ...` loses it).

### Closures: `filter`, `map`, `any`, `every`, `first_where`, `sort_by`

A closure `x => expression` says what to do with one element. It is only the last argument
of these list functions; `sum` adds a list up.

```irq
mod shop

pub struct Order
  total: i64
  paid: bool

pub fn paid_total(orders: list<Order>, minimum: i64) -> i64
  body:
    let paid: list<Order> = filter(orders, o => o.paid and o.total >= minimum)
    return sum(map(paid, o => o.total))
```

| Call | Gives |
|---|---|
| `filter(xs, x => cond)` | the elements where `cond` is true, in order |
| `map(xs, x => value)` | `list<T>` of each element's value |
| `any(xs, x => cond)` / `every(xs, x => cond)` | `bool`; stops at the first answer |
| `first_where(xs, x => cond)` | `opt<T>`: the first element where `cond` is true |
| `sort_by(xs, x => key)` | the list ordered by the key (an integer, `dec`, `str` or `bool`); equal keys keep their order |
| `sum(xs)` | the total of a list of integers or `dec`; traps on `Overflow` like `+` |

- The body is one expression. It reads the locals around it (`minimum` above) and changes
  none; its effects (`reads: io`, a database) belong to the function it is in.
- The parameter is a new name: not a local, a parameter or a constant of the function.
- A closure cannot use `try`. When a step can fail, write a `for` loop.
- `all`, `find` and `count` are spelled `every`, `first_where` and `len(filter(...))`.

### The proven-in-bounds loop

Inside `while i < len(xs):` (also when combined with `and`), `get(xs, i)` and
`set(xs, i, v)` cannot fail, so they need **no** `try`. The proof lasts until `i` changes or
`xs` is replaced in that iteration (updating `xs` with `push`/`set` on itself keeps it):

```irq
mod doubling

pub fn double_all(xs: list<i64>) -> list<i64>
  body:
    let mut out: list<i64> = xs
    let mut i: u64 = 0
    while i < len(out):
      out = set(out, i, get(out, i) * 2)
      i = i + 1
    return out

pub fn evens(xs: list<i64>) -> list<i64>
  body:
    let mut out: list<i64> = []
    for x in xs:
      if x % 2 == 0:
        out = push(out, x)
    return out
```

Nested lists work the same way: `list<list<str>>`, `get(grid, row)` returns a `list<str>`.

### Maps

A `map<K, V>` stores values by key. Keys are `str` or an integer type (`i32`, `i64`, `u32`,
`u64`); values are anything a list can hold. A map is **always ordered by key**, so `keys`,
`values`, `for` loops over them, and printed output are the same on every run.

```irq
mod wordcount

pub fn count_words(text: str) -> map<str, i64>
  body:
    let mut counts: map<str, i64> = {}
    for word in split(text, " "):
      if len(word) > 0:
        match lookup(counts, word):
          some(n):
            counts = put(counts, word, n + 1)
          none:
            counts = put(counts, word, 1)
    return counts

pub fn report(text: str) -> str
  body:
    let counts: map<str, i64> = count_words(text)
    let mut out: str = ""
    for word in keys(counts):
      match lookup(counts, word):
        some(n):
          out = out + word + "=" + to_str(n) + " "
        none:
          out = out + word + "=? "
    return out
```

`irq run wordcount.irq count_words "b a b"` → `{"status":"ok","value":{"a":1,"b":2}}`.

| Call | Result | Notes |
| --- | --- | --- |
| `{}` / `{"a": 1, "b": 2}` | a map | `{}` takes its type from context; a literal may not repeat a key |
| `lookup(m, k)` | `opt<V>` | the only way to read a value: a missing key is `none` |
| `put(m, k, v)` | the map with `k` set to `v` | adds or replaces |
| `remove(m, k)` | the map without `k` | no error if `k` is absent |
| `has(m, k)` | `bool` | |
| `keys(m)` / `values(m)` | `list<K>` / `list<V>` | in key order |
| `len(m)` | `u64` | number of entries |

- Write `m = put(m, k, v)` and `m = remove(m, k)` (the same variable on both sides): the
  compiler updates the map in place.
- There is no `m[k]`: use `lookup`. You cannot `for` over a map directly: loop over
  `keys(m)` or `values(m)`.
- `==` / `!=` compare maps entry by entry; there is no `<`.
- `irq run` prints a map as a JSON object; integer keys become strings (`{"3":"a"}`).

---

## 13. Strings and JSON

- `str` holds Unicode text. `len(s)` counts **characters** (code points), and every position
  is a character position. `len("عالم") == 4`.
- `+` joins strings. Convert numbers with `to_str(n)`.
- `==` / `!=` compare strings, and `<` `<=` `>` `>=` order them by character code
  (`"B" < "a"`, as in a dictionary that puts capitals first).
- A string literal is one line; use `\n` for a newline.

| Function | Result | Fails with |
| --- | --- | --- |
| `len(s)` | `u64` number of characters | |
| `char_at(s, i)` | one-character `str` | `OutOfBounds` |
| `code_at(s, i)` | the character's code as `u32` (`"A"` → 65) | `OutOfBounds` |
| `slice(s, start, end)` | characters `start .. end-1` | `OutOfBounds` |
| `split(s, sep)` | `list<str>`; `split(s, "")` gives the characters | |
| `parse_i64(s)` | `i64` | `InvalidNumber` |
| `contains(s, part)` / `starts_with(s, p)` / `ends_with(s, p)` | `bool` | |
| `index_of(s, part)` | `opt<u64>`: the character position of the first `part` | |
| `replace(s, from, to)` | every `from` replaced (an empty `from` changes nothing) | |
| `trim(s)` | without spaces and line breaks at both ends | |
| `upper(s)` / `lower(s)` | in capitals / small letters (Unicode) | |
| `join(parts, sep)` | a `list<str>` joined with `sep` | |
| `to_str(x)` | text of an integer, `bool` or `str` | |

```irq
mod text

pub fn initials(name: str) -> str
  body:
    let mut out: str = ""
    for word in split(name, " "):
      if len(word) > 0:
        match char_at(word, 0):
          ok(c):
            out = out + c
          err(e):
            pass
    return out

pub fn sum_csv(line: str) -> i64 | err(InvalidNumber, Overflow)
  body:
    let mut total: i64 = 0
    for part in split(line, ","):
      total = try checked_add(total, try parse_i64(part))
    return ok(total)
```

`irq run text.irq initials "Ada Lovelace"` → `{"status":"ok","value":"AL"}`.

### JSON

`encode_json(value)` writes any value as JSON text. `decode_json(text)` reads JSON into the
type the context asks for and fails with `InvalidData`:

```irq
mod api

pub enum Status
  Pending
  Shipped(tracking: str)

pub struct Order
  id: i64
  items: list<str>
  note: opt<str>
  status: Status

pub fn parse_order(text: str) -> Order | err(InvalidData)
  body:
    return ok(try decode_json(text))

pub fn reply(text: str) -> str
  body:
    match parse_order(text):
      ok(order):
        return encode_json(order)
      err(e):
        return "{\"error\": \"InvalidData\"}"
```

```text
$ irq run api.irq reply '{"id": 7, "items": ["tea"], "status": {"Shipped": {"tracking": "Z9"}}}'
{"status":"ok","value":"{\"id\":7,\"items\":[\"tea\"],\"note\":null,\"status\":{\"Shipped\":{\"tracking\":\"Z9\"}}}"}
```

**The type comes from context**, like `[]` and `none`: write
`let x: T = try decode_json(text)`, `return ok(try decode_json(text))`, or an assignment. A
bare `decode_json(...)`, or `match decode_json(...)`, has no type and is rejected. To handle
the error locally, decode in a small `-> T | err(InvalidData)` function and `match` its result,
as above.

| IRQ value | JSON |
| --- | --- |
| integers, `bool`, `str` | number, `true`/`false`, string |
| `list<T>` | array |
| struct | object with every field, in declaration order |
| `opt<T>` | the value, or `null` |
| `map<K, V>` | object in key order; integer keys are strings (`{"3": ...}`) |
| enum variant without fields / with fields | `"Pending"` / `{"Shipped": {"tracking": "Z9"}}` |

**Decoding is strict.** Each of these is `InvalidData`:

- **Malformed text:** text that is not exactly one JSON value, or a duplicate object key.
- **Wrong numbers:**
  - a number with a fraction or exponent (`1.0`, `1e2`);
  - a number outside the target type (`-1` for `u32`);
  - an integer map key not in canonical form (`"07"`, `"-0"`).
- **Wrong struct fields:** a missing field that is not `opt` (a missing `opt` field is `none`),
  or an unknown field.
- **Wrong variant:** an unknown variant, or the wrong shape for a variant.

Unexpected input is never ignored.


### Times

A time is an `i64`: milliseconds since 1970-01-01 00:00 UTC, as `now_ms(clock)` gives.
`format_time(ms, pattern)` writes it and `parse_time(text, pattern)` reads it back; in a
pattern `YYYY` is the year, `MM` the month, `DD` the day, `hh` the hour (00-23), `mm` the
minute, `ss` the second and `SSS` the millisecond, and any other character stands for
itself. `parse_time` fails with `InvalidTime` unless the text matches the pattern exactly
and names a real date (`2026-02-30` does not).

```irq
mod times

pub fn days_between(a: str, b: str) -> i64 | err(InvalidTime)
  body:
    let from: i64 = try parse_time(a, "YYYY-MM-DD")
    let to: i64 = try parse_time(b, "YYYY-MM-DD")
    return ok((to - from) / 86400000)

pub fn in_baghdad(ms: i64) -> str
  body:
    return format_time(ms + 3 * 3600000, "DD/MM/YYYY hh:mm")
```

Times are UTC; add an offset for local time (Baghdad is UTC+3). `weekday(ms)` is 1 for
Monday to 7 for Sunday.
---

## 14. Structs and enums

```irq
mod geometry

pub struct Point
  x: i64
  y: i64

pub struct Segment
  start: Point
  end: Point

pub fn manhattan(a: Point, b: Point) -> i64
  body:
    let mut dx: i64 = a.x - b.x
    let mut dy: i64 = a.y - b.y
    if dx < 0:
      dx = -dx
    if dy < 0:
      dy = -dy
    return dx + dy

pub fn moved(s: Segment, by: i64) -> Segment
  body:
    let mut out: Segment = s
    out.start.x = out.start.x + by
    out.end.x = out.end.x + by
    return out

pub fn demo() -> i64
  body:
    let a: Point = Point(x: 1, y: 2)
    let b: Point = Point(y: 6, x: 4)
    return manhattan(a, b)
```

- Define with `struct Name` and one `field: Type` per line (2 spaces).
- Construct with **every field by name**, in any order: `Point(x: 1, y: 2)`.
- Read with `p.x`; assign with `p.x = ...` (the variable must be `let mut`), including nested
  fields `s.end.y = 0`.
- Structs may contain other structs and lists (including a list of the same struct), but not
  themselves directly.
- `==` / `!=` compare all fields.
- A `pub fn` cannot expose (take or return) a struct that is not `pub struct`.
- `irq run` prints struct results as JSON objects:
  `{"status":"ok","value":{"x":-3,"tags":["a","b"]}}`.

### Enums

An **enum** is a value that is exactly one of several **variants**. A variant may carry
named fields. Use an enum wherever a value has a fixed set of shapes: a status, a command, a
result with details, a message.

```irq
mod payments

pub enum Status
  Pending
  Paid(amount: u64, receipt: str)
  Refunded(amount: u64)
  Cancelled

pub struct Order
  id: i64
  status: Status

pub fn describe(s: Status) -> str
  body:
    match s:
      Pending:
        return "waiting for payment"
      Paid(p):
        return "paid " + to_str(p.amount) + ", receipt " + p.receipt
      Refunded(r):
        return "refunded " + to_str(r.amount)
      Cancelled:
        return "cancelled"

pub fn pay(o: Order, amount: u64) -> Order | err(AlreadyPaid)
  body:
    if o.status != Pending:
      return err(AlreadyPaid)
    let mut out: Order = o
    out.status = Paid(amount: amount, receipt: "R-" + to_str(o.id))
    return ok(out)

pub fn demo() -> str | err(AlreadyPaid)
  body:
    let o: Order = Order(id: 7, status: Pending)
    let paid: Order = try pay(o, 120)
    return ok(describe(paid.status))
```

`irq run payments.irq demo` → `{"status":"ok","value":"paid 120, receipt R-7"}`.

**Defining.** `enum Name`, then one variant per line indented 2 spaces: `Name` or
`Name(field: Type, ...)`. Add `pub` to use it from other modules. Variant names are unique in
a module (two enums cannot share a variant name), and differ from struct, enum and function
names. A variant cannot hold `Dir`, and an enum cannot contain itself except through a list
(`Node(children: list<Tree>)`).

**Building.** Write the variant: `Pending`, or with every field by name, in any order:
`Paid(amount: 120, receipt: "R-7")`. From another module: `orders.Pending`,
`orders.Paid(...)`.

**Matching.** `match value:` with **one arm per variant, in declaration order**:

- `Variant:` for a variant without fields;
- `Variant(name):` for a variant with fields. `name` holds the fields: read them as
  `name.field`.

There is no catch-all `_` arm. When you add a variant later, the compiler points at every
`match` that must handle it. Like other blocks, a `match` whose every arm returns ends the
function; otherwise put a `return` after it.

**Comparing.** `==` and `!=` compare variant and fields. Enums have no order (`<`). An enum
has no fields of its own: `s.amount` is an error; use `match` to reach a variant's fields.

**Output.** `irq run` prints a variant without fields as `"Pending"` and one with fields as
`{"Paid":{"amount":120,"receipt":"R-7"}}`.

---

## 15. Modules and projects

A **module** is one file starting with `mod name`. A **project** is a directory with an
`irq.toml` manifest that lists the module files:

```toml
[package]
name = "shapes"
sources = ["src/app.irq", "src/geo.irq", "src/math.irq"]
```

The manifest is a deliberately small subset of TOML: exactly a `[package]` table with
`name` (an ASCII identifier) and `sources` (a one-line array of relative `.irq` paths inside
the project). Anything else is rejected rather than ignored.

Inside a module:

```text
mod app
use geo                          # one `use` per line, right after `mod`
use math

fn f() -> i64
  body:
    let p: geo.Point = geo.Point(x: 1, y: 2)   # qualified type and constructor
    return geo.distance(p, geo.origin())       # qualified call
```

- `use m` makes `m.f(...)`, `m.S`, `m.S(...)`, `m.E` and its variants `m.Variant` /
  `m.Variant(...)` available. In a `match`, arms name variants without the module.
- `use geometry as geo` gives the module a shorter name in this file: `geo.area(...)`,
  `geo.Point`. The file then writes it only as `geo.`, and no local, parameter or loop
  variable may be named `geo`. Errors and other files still name it `geometry`.
- Only `pub fn`, `pub struct` and `pub enum` are visible from other modules.
- Import cycles (`a` uses `b` uses `a`) are rejected.
- Module names must be unique in a project.

Commands:

```sh
irq check-project examples/project                    # check every module together
irq run-project examples/project app demo             # run app.demo
irq test-project examples/project                     # run every module's tests
irq emit-rust-project examples/project > out.rs       # the generated Rust
```

`irq check file.irq` on a single file that has `use` reports `unknown module ... needs a
project`; use `check-project`.

### Packages: `[dependencies]`

A project can use other IRQ packages, from git at a fixed commit or from a folder:

```toml
[dependencies]
textutil = { git = "https://github.com/someone/textutil.git", rev = "6d8057108c6200e48a161b931e784f55750ce2d2", allow = [] }
client = { path = "../client", allow = ["http", "clock"] }
```

```sh
irq fetch .          # download git packages into .irq/deps and write irq.lock
irq check-project .  # their modules are checked with yours: `use textutil`
```

- **`rev` is a full commit hash.** A branch or tag can move; a commit cannot.
- **`irq.lock` holds a SHA-256 of each git package's files.** Commit it. Checking,
  running and building never use the network: a package that is not fetched, or whose
  files differ from the lock, is an error (`IRQ-PROJECT-LOCK`). Put `.irq/` in
  `.gitignore`.
- **`allow` is what the package may do.** Capabilities reach code only as arguments
  ([§16](#16-files-and-capabilities)), so a package whose functions take none cannot
  touch files, the network, the clock or anything else. A function that takes a
  capability missing from `allow` stops the load (`IRQ-PROJECT-PERMISSION`), naming the
  function. The names are the parameter names: `dir`, `stdout`, `stderr`, `stdin`, `env`,
  `clock`, `db`, `current_user`, `secrets`, `http`, `uploads`, `mail`, `events`.
- A package is a project like yours: its `irq.toml` name is the dependency's name, and
  its module names must not clash with yours. A package cannot have dependencies of its
  own yet.

---

## 16. Files and capabilities

IRQ has **no global file access**. A function can only read or write files through a value of
type `Dir`: a capability for one directory that the **host** grants (on the command line, the
path you pass for a `Dir` parameter). A program cannot create a `Dir` from a string, store
one in a struct or list, or compare two.

### Effects

A function that reads files declares `reads: fs`; one that writes declares `writes: fs`. A
function that calls such a function must declare the same effect. The compiler enforces this
across the whole call graph, so a function without `reads: fs` provably never reads a file.

```irq
mod notes

pub fn count_lines(data: Dir, name: str) -> u64 | err(NotFound, Denied, InvalidPath, InvalidData)
  reads: fs
  body:
    let text: str = try read_text(data, name)
    let mut n: u64 = 0
    for line in split(text, "\n"):
      if len(line) > 0:
        n = n + 1
    return ok(n)

pub fn append_note(data: Dir, note: str) -> () | err(NotFound, Denied, InvalidPath, InvalidData, IoError)
  reads: fs
  writes: fs
  body:
    let mut text: str = ""
    if try path_exists(data, "notes.txt"):
      text = try read_text(data, "notes.txt")
    try write_text(data, "notes.txt", text + note + "\n")
    return ok(())
```

```sh
mkdir -p data && echo "first" > data/notes.txt
irq run notes.irq append_note ./data "second"   # {"status":"ok","value":null}
irq run notes.irq count_lines ./data notes.txt  # {"status":"ok","value":2}
```

### File functions

| Function | Result | Fails with |
| --- | --- | --- |
| `read_text(d, path)` | file contents as `str` (UTF-8, at most 16 MiB) | `NotFound`, `Denied`, `InvalidPath`, `InvalidData` |
| `write_text(d, path, text)` | `()`; creates or replaces the file | `NotFound`, `Denied`, `InvalidPath`, `IoError` |
| `list_dir(d, path)` | sorted names (`"."` is the directory itself) | `NotFound`, `Denied`, `InvalidPath` |
| `path_exists(d, path)` | `bool` | `Denied`, `InvalidPath` |
| `subdir(d, path)` | a narrower `Dir` | `NotFound`, `Denied`, `InvalidPath` |

### Path rules (checked at run time)

Paths are relative, separated by `/`, and stay inside the granted directory. These are
rejected with `InvalidPath`: an empty path, a leading `/`, any `..` or `.` component, `\`,
`:`, NUL, a component longer than 255 bytes or a path longer than 4096 bytes; on Windows also
device names (`CON`, `NUL`, `COM1`, ...) and components ending in `.` or a space. Any symbolic
link on the way is refused with `Denied`.

This protects against path tricks in IRQ code. It is not an operating-system sandbox; see
[`threat-model.md`](threat-model.md) for the exact guarantees.

`irq interpret` does not grant directories: run file programs with `irq run`.

### Command-line programs: terminal, environment, clock

The terminal, the environment and the clock are capabilities too. A program receives them
only as parameters of its entry function, and every function that uses one declares it:

| Capability | Functions | Effect to declare |
| --- | --- | --- |
| `Stdout`, `Stderr` | `print(stream, text) -> () \| err(IoError)`, writes `text` exactly (add `"\n"` yourself) | `writes: io` |
| `Stdin` | `read_line(input) -> opt<str>` (`none` at end of input; the line break is removed), `read_all(input) -> str`; both `\| err(IoError, InvalidData)` | `reads: io` |
| `Env` | `env_var(env, name) -> opt<str>` (`none` if unset or not Unicode) | `reads: env` |
| `Clock` | `now_ms(clock) -> i64`, milliseconds since 1970-01-01 UTC | `reads: clock` |

Effects list resources separated by `, `: `reads: clock, env, fs, io`, `writes: fs, io`, or
`none`. Like files, these effects are checked through every call. A function without
`writes: io` provably never prints.

A program is a module with `pub fn main`:

- its parameters are only capabilities, plus an optional final `args: list<str>` that
  receives the command-line arguments;
- it returns `()`, optionally `| err(...)`.

```irq
mod greet

pub fn main(env: Env, out: Stdout, err_out: Stderr, args: list<str>) -> () | err(IoError, NoNames)
  reads: env
  writes: io
  body:
    if len(args) == 0:
      try print(err_out, "usage: greet NAME...\n")
      return err(NoNames)
    let mut greeting: str = "Hello"
    match env_var(env, "GREETING"):
      some(g):
        greeting = g
      none:
        greeting = "Hello"
    for name in args:
      try print(out, greeting + ", " + name + "!\n")
    return ok(())
```

```sh
irq build --bin greet.irq greet     # a native executable
./greet Ada Bob                     # Hello, Ada!  Hello, Bob!
GREETING=Salam ./greet Ada          # Salam, Ada!
./greet                             # stderr: "usage: greet NAME..." then "error: NoNames"; exit 1
```

The executable's own output is all that appears on stdout. A declared error prints
`error: Name` on stderr and exits with 1; a trap prints `trap: Name` and exits with 3.

`irq run` and `irq interpret` run `main` (or any function) the same way. They grant the
capabilities, pass stdin through, and print the JSON result line after the program's
output. `examples/cli/` has `wc`, `greet` and `tally`.

To read lines until the end of input:

```text
let mut done: bool = false
while not done:
  match try read_line(input):
    some(line):
      ...
    none:
      done = true
```

---

## 17. Built-in function reference

Built-ins are ordinary calls; they cannot be redefined. "Fails with" means the call is
fallible and needs `try` or `match`.

| Function | Arguments | Result | Fails with |
| --- | --- | --- | --- |
| `len(x)` | `list<T>`, `map<K, V>` or `str` | `u64` | |
| `put(m, k, v)` / `remove(m, k)` | `map<K, V>`, `K`[, `V`] | `map<K, V>` | |
| `lookup(m, k)` | `map<K, V>`, `K` | `opt<V>` | |
| `has(m, k)` | `map<K, V>`, `K` | `bool` | |
| `keys(m)` / `values(m)` | `map<K, V>` | `list<K>` / `list<V>` | |
| `push(xs, v)` | `list<T>`, `T` | `list<T>` | |
| `get(xs, i)` | `list<T>`, `u64` | `T` | `OutOfBounds`* |
| `set(xs, i, v)` | `list<T>`, `u64`, `T` | `list<T>` | `OutOfBounds`* |
| `split(s, sep)` | `str`, `str` | `list<str>` | |
| `char_at(s, i)` | `str`, `u64` | `str` | `OutOfBounds` |
| `code_at(s, i)` | `str`, `u64` | `u32` | `OutOfBounds` |
| `slice(s, a, b)` | `str`, `u64`, `u64` | `str` | `OutOfBounds` |
| `to_str(x)` | integer, `bool`, `dec` or `str` | `str` | |
| `parse_i64(s)` | `str` | `i64` | `InvalidNumber` |
| `encode_json(v)` | any storable value | `str` | |
| `error_message(e)` | the `e` of an `err(e)` arm | `str` (`""` without a message) | |
| `let x: T = try decode_json(s)` | `str` | `T` from context | `InvalidData` |
| `to_i32(x)` `to_i64(x)` `to_u32(x)` `to_u64(x)` | any integer | that type | `Overflow` when lossy (§4) |
| `checked_add/sub/mul(a, b)` | two of the same integer type | that type | `Overflow` |
| `min(a, b)` / `max(a, b)` | two integers of one type, two `dec` or two `str` | that type | |
| `range(a, b)` | two integers of one type | only in `for i in range(a, b):` | |
| `abs(n)` | `i32`, `i64` or `dec` | that type | `Overflow` (only for the smallest value) |
| `to_dec(n)` / `int_part(d)` | integer / `dec` | `dec` / `i64` | — / `Overflow` |
| `parse_dec(s)` | `str` | `dec` | `InvalidNumber` |
| `round_dec(d, p)` / `format_dec(d, p)` | `dec`, literal 0-6 | `dec` / `str` | |
| `sort(xs)` / `reverse(xs)` | a list (`sort`: of integers, `str` or `bool`) | that list type | |
| `filter(xs, x => c)` / `sort_by(xs, x => k)` | a list, a closure | that list type | |
| `map(xs, x => v)` | a list, a closure | `list<V>` | |
| `any` / `every(xs, x => c)` | a list, a closure | `bool` | |
| `first_where(xs, x => c)` | a list, a closure | `opt<T>` | |
| `sum(xs)` | a list of integers or `dec` | its element type | traps on `Overflow` |
| `contains`, `starts_with`, `ends_with` | two `str` | `bool` | |
| `index_of(s, part)` | two `str` | `opt<u64>` | |
| `replace(s, from, to)`, `trim(s)`, `upper(s)`, `lower(s)` | `str` | `str` | |
| `join(parts, sep)` | `list<str>`, `str` | `str` | |
| `format_time(ms, pattern)` | `i64`, `str` | `str` | |
| `parse_time(text, pattern)` | `str`, `str` | `i64` | `InvalidTime` |
| `weekday(ms)` | `i64` | `u32`: 1 Monday ... 7 Sunday | |
| `checked_div/rem(a, b)` | two of the same integer type | that type | `DivisionByZero`, `Overflow` |
| `read_text(d, p)` | `Dir`, `str` | `str` | `NotFound`, `Denied`, `InvalidPath`, `InvalidData` |
| `write_text(d, p, t)` | `Dir`, `str`, `str` | `()` | `NotFound`, `Denied`, `InvalidPath`, `IoError` |
| `list_dir(d, p)` | `Dir`, `str` | `list<str>` | `NotFound`, `Denied`, `InvalidPath` |
| `path_exists(d, p)` | `Dir`, `str` | `bool` | `Denied`, `InvalidPath` |
| `file_size(d, p)` | `Dir`, `str` | `u64`: bytes | `NotFound`, `Denied`, `InvalidPath` |
| `read_f32s(d, p, offset, count)` | `Dir`, `str`, `u64`, `u64` | `list<f64>`: `count` little-endian float32 from byte `offset` | `NotFound`, `Denied`, `InvalidPath`, `InvalidData` (past the end, NaN or infinity) |
| `read_i32s(d, p, offset, count)` | `Dir`, `str`, `u64`, `u64` | `list<i64>`: little-endian int32 | `NotFound`, `Denied`, `InvalidPath`, `InvalidData` |
| `read_bytes(d, p, offset, count)` | `Dir`, `str`, `u64`, `u64` | `list<u32>`: one per byte | `NotFound`, `Denied`, `InvalidPath`, `InvalidData` |
| `from_utf8(bytes)` | `list<u32>` | `str` | `InvalidData` |
| `write_bytes(d, p, bytes)` / `append_bytes(d, p, bytes)` | `Dir`, `str`, `list<u32>` | `()`: the whole file / at its end | `NotFound`, `Denied`, `InvalidPath`, `IoError`, `InvalidData` (a value over 255) |
| `append_f32s(d, p, xs)` | `Dir`, `str`, `list<f64>` | `()`: little-endian float32 at the end | the same (`InvalidData`: too large for float32) |
| `append_i32s(d, p, xs)` | `Dir`, `str`, `list<i64>` | `()`: little-endian int32 at the end | the same (`InvalidData`: outside int32) |
| `subdir(d, p)` | `Dir`, `str` | `Dir` | `NotFound`, `Denied`, `InvalidPath` |
| `print(o, text)` | `Stdout` or `Stderr`, `str` | `()` | `IoError` |
| `read_line(i)` / `read_all(i)` | `Stdin` | `opt<str>` / `str` | `IoError`, `InvalidData` |
| `env_var(e, name)` | `Env`, `str` | `opt<str>` | |
| `now_ms(c)` | `Clock` | `i64` | |
| `assert(cond)` | `bool` (only in a `test`) | `()` | a false one fails the test |
| `text(s)` / `element(name, {attrs}, [children])` / `fragment([..])` / `page(title, [..])` | see [web.md](web.md#pages-html) | `Html` | |
| `redirect(path)` / `sign_in(path, token)` / `sign_out(path)` | a path in the app | `Redirect` | |
| `let rows: list<R> = try query(db, "SQL", [v...])` | `Db`, literal `str`, values | `list<R>` from context | `DbError` |
| `let row: R = try query_one(db, "SQL", [v...])` | the same | `R` (the first row) | `NotFound`, `DbError` |
| `let row: opt<R> = try query_opt(db, "SQL", [v...])` | the same | `opt<R>` | `DbError` |
| `execute(db, "SQL", [v...])` / `insert(db, ...)` | the same | rows changed `u64` / new id `i64` | `DbError` |

The database built-ins exist in irq-web apps ([web.md](web.md#the-database)).

\* not fallible inside the proven `while i < len(xs):` loop ([§12](#12-lists-and-maps)).

---

## 18. Static verification with `irq verify`

`irq verify file.irq` asks an SMT solver (Z3) to prove each function's contracts **for all
inputs**, before the program runs. For each function it reports one verdict:

| Verdict | Meaning |
| --- | --- |
| `proven` | the contracts hold for every input that satisfies `requires` |
| `refuted` | a counterexample exists; it is printed and really fails when run |
| `unknown` | not decided, with a `reason` (for example a list, or no solver installed) |
| `no_contracts` | nothing to prove |

```irq
mod verified

pub fn clamp(x: i64, low: i64, high: i64) -> i64
  requires: low <= high
  ensures: result >= low and result <= high
  body:
    if x < low:
      return low
    if x > high:
      return high
    return x

pub fn half(x: i64) -> i64
  ensures: result * 2 == x
  body:
    return x / 2
```

```text
$ irq verify verified.irq
{"status":"refuted","kind":"verify","solver":true,"functions":[
  {"function":"clamp","obligations":3,"verdict":"proven"},
  {"function":"half","obligations":1,"verdict":"refuted","obligation":"ensures","counterexample":{"x":"1"}}]}
```

What it means precisely:

- **Partial correctness with respect to traps:** a path that traps owes nothing; every path
  that returns must satisfy `ensures`.
- **Modular:** a call is replaced by what the callee's contracts say (`requires` is checked at
  the call, `ensures` is assumed after it). Callees with weak contracts lead to `unknown`
  rather than a false `refuted`.
- **Supported code:** integer and `bool` code, including `while` loops and
  `for i in range(a, b)` loops with `break` and `continue`. Code with lists, strings or
  files gets `unknown` with the reason.
- **Loops need no annotations.** `irq verify` infers their invariants: it compares each
  variable the loop changes with `0`, with the values variables had before the loop, with
  the other variables the loop changes and with the loop's position, and keeps the
  comparisons the solver proves hold on entry and after every way around the body. A
  contract that needs more than that is `unknown`, for example
  `ensures: result == n * n` for a loop adding odd numbers.
- **A counterexample is always real.** One found through a loop or a call might come from
  the inferred invariants or the callee's contract saying less than the code does, so
  `irq verify` runs the function on it in the interpreter: it is `refuted` only when that
  run breaks a contract, and `unknown` otherwise.
- Exit code: `0` when nothing is refuted, `1` when something is.

---

## 19. Toolchain reference

| Command | What it does |
| --- | --- |
| `irq check <file.irq>` | parse and type-check one module; print JSON |
| `irq check-project <dir>` | check a project (all modules, imports, privacy, cycles) |
| `irq fetch <dir>` | download git `[dependencies]` and write `irq.lock` ([§15](#packages-dependencies)) |
| `irq run <file.irq> <fn> [args...]` | compile with `rustc` and run one function |
| `irq interpret <file.irq> <fn> [args...]` | run with the reference interpreter (no `rustc`, no `Dir`); it compiles each non-generic function to bytecode on its first call, and `IRQ_INTERPRETER=tree` runs everything on the slower tree interpreter instead |
| `irq run-project <dir> <module> <fn> [args...]` | compile a project and run `module.fn` |
| `irq verify <file.irq>` | prove contracts with Z3 ([§18](#18-static-verification-with-irq-verify)) |
| `irq test <file.irq>` | run the file's `test` blocks in the interpreter ([§11](#tests-test-and-irq-test)) |
| `irq fmt <file.irq>` | print the canonical formatting to stdout (comments kept) |
| `irq fix <file.irq>` | apply machine fixes from the diagnostics; print the result to stdout |
| `irq fix --write <file.irq>` | the same, but save the result to the file |
| `irq --help` | list the commands (plain text, not JSON) |
| `irq emit-rust <file.irq>` | print the generated Rust |
| `irq emit-rust-project <dir>` | print the generated Rust of a project |
| `irq build <file.irq> <out.rlib>` | compile to a Rust library |
| `irq build --bin <file.irq> <out>` | compile `pub fn main` into a native command-line program |
| `irq lsp` | Language Server on stdin/stdout (diagnostics, formatting, go to definition, hover) |
| `irq mcp` | MCP server for AI agents: check, show what code may do, run it with granted capabilities in a sandbox ([mcp.md](mcp.md)) |
| `irq prompt` | print the compact language guide for AI models |

### Passing arguments to `run` / `interpret`

| Parameter type | Command-line form |
| --- | --- |
| `i32` `i64` `u32` `u64` | decimal: `42`, `-7` |
| `bool` | `true` or `false` |
| `str` | any text (quote it in your shell: `"Ada Lovelace"`) |
| `()` | `()` |
| `Dir` | a directory path (`irq run` only) |
| `Stdout`, `Stderr`, `Stdin`, `Env`, `Clock` | nothing: granted automatically |
| final `args: list<str>` | all remaining arguments |
| `dec` | a decimal: `12.5`, `-0.25` |
| `list<T>`, `map<K, V>`, `opt<T>`, structs, enums | JSON, read like `decode_json`: `'[1, 2]'`, `'{"x": 1}'`, `'"Red"'`, `null` |

### Results and exit codes

| JSON | Exit code | Meaning |
| --- | --- | --- |
| `{"status":"ok","value":...}` | 0 | success; the value as JSON (`()` is `null`, structs are objects, lists are arrays, enums are `"Variant"` or `{"Variant":{...}}`, `opt` is the value or `null`, maps are objects in key order) |
| `{"status":"err","error":"Name"}` | 1 | the function returned a declared error |
| `{"status":"error","diagnostics":[...]}` | 1 | the program did not compile ([§20](#20-diagnostics)) |
| `{"status":"usage_error","message":"..."}` | 2 | wrong command, argument count or argument format |
| `{"status":"trap","trap":"Name"}` | 3 | a trap: `Overflow`, `DivisionByZero`, `OutOfBounds`, `ContractViolation`, `StepLimit` |
| `{"status":"timeout",...}` | 4 | `irq run` exceeded its time limit |

### Environment variables

| Variable | Effect |
| --- | --- |
| `IRQ_TIMEOUT_SECONDS` | wall-clock limit for `irq run` (default `10`) |
| `IRQ_Z3` | path to the Z3 binary for `irq verify` (default: `z3` on `PATH`) |

### Editors

`irq lsp` works with any LSP client. Setup for Helix, Neovim and VS Code is in
[`editors.md`](editors.md). In an irq-web app it checks each file as part of the whole app
([web.md](web.md#in-the-editor)).

---

## 20. Diagnostics

When a program does not compile, every command prints:

```json
{
  "schema_version": "1.1.0",
  "status": "error",
  "diagnostics": [
    {
      "code": "E0206",
      "kind": "type_error",
      "severity": "error",
      "message": "cannot assign to immutable variable `x`; declare it with `let mut`",
      "labels": [{"primary": true, "file": "m.irq", "line": 5, "column": 5,
                  "start": 61, "end": 66, "message": "here"}],
      "fixes": [{"line": 5, "find": "let x", "replace": "let mut x"}]
    }
  ]
}
```

- `line` / `column` are 1-based; `column` counts characters. `start` / `end` are UTF-8 byte
  offsets in the file.
- All independent parse errors are reported together, and type errors point at the exact
  statement.
- `fixes` is a list of mechanical edits. `irq fix file.irq` applies them repeatedly and
  prints the fixed source to stdout and `{"status":"fix","applied":N,"remaining_errors":M}`
  to stderr. `irq fix --write file.irq` saves the result to the file instead and adds
  `"written":true` (or `false` when there was nothing to fix).
- Habits of other languages get a fix too: `&&` → `and`, `||` → `or`, `!x` → `not x`,
  `x += 1` → `x = x + 1` (also `-=` `*=` `/=` `%=`), `elif` → `else if`,
  `True`/`False`/`None`/`null`/`nil` → `true`/`false`/`none`, `String`/`int`/`usize`/`boolean`
  → `str`/`i64`/`u64`/`bool`, `for i in a..b:` → `for i in range(a, b):`, and a colon after a
  signature is dropped. Each fix is one edit on one line; `irq fix` applies one and checks
  again.
- The full JSON Schema is [`diagnostic.schema.json`](diagnostic.schema.json).

### Error codes

| Code | Kind | Typical cause |
| --- | --- | --- |
| `E0001` | lexical | file larger than 1 MiB |
| `E0002` | lexical | bad character, tab, unterminated string, comment after code |
| `E0003` | lexical | more than 100,000 tokens |
| `E0100` | parse | malformed statement, missing type on `let`, bad indentation |
| `E0101` | parse | malformed expression, reserved word used as a name |
| `E0102` | parse | nesting too deep |
| `E0200` | type | unsupported construct, private struct exposed |
| `E0201` | type | duplicate name |
| `E0202` | type | unreachable code |
| `E0203` | type | wrong return form or unused result |
| `E0204` | type | type mismatch in an expression, unhandled fallible call |
| `E0205` | type | unknown name, function or module |
| `E0206` | type | assignment to an immutable variable |
| `E0207` | type | a path without `return` |
| `E0208` | type | duplicate function |
| `E0209` | type | non-`bool` condition |
| `E0300` | codegen | unknown entry function, argument type not runnable |
| `E0301` / `E0401` | backend | `rustc` failed / not installed |
| `E0400` | io | cannot read the input file |
| `E0402` | io | cannot write the built program |
| `E0403` | usage | wrong command line |
| `E0600` | web | irq-web app error: routes, settings, migrations |
| `IRQ-PROJECT-*` | project | manifest, path, duplicate module, limits |

---

## 21. Common mistakes

These are the mistakes people and models make most often when they bring habits from other
languages, with what the compiler says.

| You wrote | Write instead | Compiler says |
| --- | --- | --- |
| `let x = 1` | `let x: i64 = 1` | `E0100 let declaration requires an explicit type` |
| `x += 1` | `x = x + 1` | `E0100 unsupported statement` |
| `a && b`, `a \|\| b`, `!a` | `a and b`, `a or b`, `not a` | `E0101 && does not exist; write and` |
| `m["k"]`, `xs[i]` | `lookup(m, "k")`, `try get(xs, i)` | `E0101 indexing with [...] does not exist` |
| `for k in m:` | `for k in keys(m):` | `E0203 ... loop over keys(m) or values(m)` |
| `for i in 0..n:` | a `while` loop with a counter | `E0101` |
| `x = 1  # note` | the comment on its own line | `E0002 comments must occupy a line by themselves` |
| `cond ? a : b` / `a if c else b` | an `if` statement | `E0002` / `E0101` |
| `3.5`, `0x10`, `1_000` | integers only, decimal, no separators | `E0101` |
| `null`, `None` | `opt<T>` with `some(v)` / `none` | `E0101 reserved word` |
| `x + 1` where `x: opt<i64>` | `match x:` then `some(v):` / `none:` | `E0204 ... may be none; read it with match` |
| `a + b` with `i64` and `u64` | convert: `a + try to_i64(b)` | `E0204 arithmetic operands must have the same integer type` |
| `"n=" + n` | `"n=" + to_str(n)` | `E0204` |
| `get(xs, i)` (outside the proven loop) | `try get(xs, i)` or `match` | `E0204 ... handle it with try get(...)` + fix |
| `to_i64(u)` where `u: u64` | `try to_i64(u)` | `E0204 ... can lose data` + fix |
| `return a` in `-> T \| err(...)` | `return ok(a)` | `E0203 ... must return ok(value) or err(Name)` |
| assigning a `let` | `let mut` | `E0206` + fix |
| `let x` twice in one function | a different name | `E0201` |
| function ending in `if` without `else` | add a final `return` | `E0207` |
| `if n:` | `if n != 0:` | `E0209 if condition must be bool` |
| `_:` arm, `default:`, `switch`/`case` | one `match` arm per variant, in declaration order | `E0204 a catch-all _ arm is not allowed` |
| `s.amount` on an enum value | `match s:` then `Paid(p):` and `p.amount` | `E0204 ... is an enum; use match` |
| `Paid(120, "R")` | `Paid(amount: 120, receipt: "R")` | `E0204 build a variant with named fields` |
| `s < "b"` on strings | compare `code_at` values | `E0204 ordered comparison requires matching integer types` |
| `f(x)` whose result is not `()` | `let r: T = f(x)` | `E0203 the ... result of this call is unused` |
| `pub fn` returning a private struct | `pub struct` | `E0200 ... exposes private struct` |
| a tab for indentation | spaces (2 per level) | `E0002` |

---

## 22. Cookbook

### Counting with a map

```irq
mod inventory

pub fn add(stock: map<str, i64>, item: str, amount: i64) -> map<str, i64>
  body:
    let mut out: map<str, i64> = stock
    match lookup(out, item):
      some(n):
        out = put(out, item, n + amount)
      none:
        out = put(out, item, amount)
    return out

pub fn count_of(stock: map<str, i64>, item: str) -> i64 | err(NotFound)
  body:
    match lookup(stock, item):
      some(n):
        return ok(n)
      none:
        return err(NotFound)

pub fn demo() -> i64 | err(NotFound)
  body:
    let mut stock: map<str, i64> = {}
    stock = add(stock, "apple", 3)
    stock = add(stock, "pear", 1)
    stock = add(stock, "apple", 2)
    return ok(try count_of(stock, "apple"))
```

### A missing value

Use `opt<T>` ([§4](#optional-values-optt)) for "maybe no value": `owner: opt<str>`. Use a
declared error (`err(NotFound)`, as in `count_of` above) when the caller should know why.

### Safe accumulation

Use `checked_add` when a sum can be large and overflow is an expected input, and declare
`Overflow`. Use plain `+` when overflow would be a bug: the trap will find it.

### Validating input at the boundary

```irq
mod validate

pub fn parse_age(text: str) -> u32 | err(InvalidNumber, OutOfRange, Overflow)
  body:
    let n: i64 = try parse_i64(text)
    if n < 0 or n > 150:
      return err(OutOfRange)
    return ok(try to_u32(n))
```

### A 2-D grid

```irq
mod grid

pub fn make(rows: u64, cols: u64) -> list<list<i64>>
  body:
    let mut g: list<list<i64>> = []
    let mut r: u64 = 0
    while r < rows:
      let mut row: list<i64> = []
      let mut c: u64 = 0
      while c < cols:
        row = push(row, 0)
        c = c + 1
      g = push(g, row)
      r = r + 1
    return g

pub fn total(g: list<list<i64>>) -> i64
  body:
    let mut sum: i64 = 0
    for row in g:
      for v in row:
        sum = sum + v
    return sum
```

### Building text

`join(parts, sep)` puts a list of strings together; build the parts with a loop:

```irq
mod report

pub fn line(names: list<str>, total: i64) -> str
  body:
    let mut parts: list<str> = []
    for n in names:
      parts = push(parts, upper(trim(n)))
    return join(sort(parts), ", ") + ": " + to_str(total)
```

---

## 23. Rules for AI code generators

If you are a model generating IRQ, follow this checklist. It is also printed by `irq prompt`
(a compact version suited to a system prompt), and `docs/llm/irq.gbnf` is a grammar for
constrained decoding that accepts every valid program.

1. Output **only** the IRQ source file: start with `mod name`, no Markdown fences, no prose.
2. Indent with spaces: sections 2, body 4, +2 per nested block. Never tabs.
3. Give every `let` an explicit type. Never redeclare a name in a function.
4. Use `let mut` for anything you assign later.
5. Keep integer types consistent; convert with `to_*`, and `try` the lossy ones.
6. For every fallible call (`get`, `set`, `parse_i64`, `char_at`, `slice`, lossy `to_*`,
   `checked_*`, file functions, your own `| err` functions), use `try` (and declare all the
   callee's errors) or `match` with both arms.
7. In a function with `| err(...)`, every `return` is `ok(...)` or `err(Name)`.
8. End every function with a `return` after any `if` without `else` and after any loop.
9. `return`, `break`, `continue` are the last statement of their block.
10. Comments only on their own lines. Operators are `and`, `or`, `not`.
11. Prefer `for x in xs:`; when you need the position, loop with
    `for i in range(0, len(xs)):` so `get`/`set` need no `try`.
12. For values by key use `map<K, V>`; read with `lookup(m, k)` (an `opt<V>`), update with
    `m = put(m, k, v)`. There is no `m[k]`.
13. For a value that may be missing use `opt<T>` (`some(v)` / `none`), never a sentinel like
    `-1`, and read it with `match` (`some(v):` then `none:`).
14. For a fixed set of shapes use an `enum`, and `match` it with one arm per variant in
    declaration order (no `_`).
15. Declare `reads: fs` / `writes: fs` when the function (or anything it calls) touches files.
16. Write precise contracts when they are easy to state; they become runtime checks and can be
    proven by `irq verify`.

**The loop that works:** generate → `irq check` → read `diagnostics` (apply `fixes`, or
`irq fix`) → repeat until `status: ok` → `irq run` / `irq verify` → done. Never guess at
syntax that is not in this guide: anything not described here does not exist.

---

## 24. Limits and what does not exist

**Not in the language (yet):** `char`, tuples, traits/interfaces, references, `null`, exceptions, global
variables, hexadecimal literals, multi-line strings, network,
randomness, processes, files other than through `Dir`, and binary data (`bytes`).

**Tooling limits:**

- `irq verify` handles loop-free integer and `bool` code; loops need invariants, which are not
  supported yet.
- `irq run` needs `rustc`; `irq interpret` needs nothing but cannot grant directories.
- The file capability is a language-level guarantee, not an OS sandbox.

**Hard limits:** 1 MiB and 100,000 tokens per file; 1024 files per project; paths up to 4096
bytes; files read up to 16 MiB.

The language is pre-1.0: small breaking changes are possible and are listed in
[`CHANGELOG.md`](../CHANGELOG.md).

---

## 25. Quick reference card

```text
mod name                              use other
[pub] struct S                        [pub] fn f(a: T, b: U) -> R [| err(E1, E2)]
  field: T                              reads: fs, io    writes: io
                                        requires: cond   ensures: cond-with-result
                                        body:
                                          statements

let x: T = e        let mut x: T = e        x = e        x.f = e
if c:  / else if c: / else:                 while c:     for x in xs:
break  continue  return e                   (last statement of their block)
match f(...):  ok(v):  err(e):              try f(...)   ok(v)   err(Name)
[pub] enum E  /  Variant  /  Variant(f: T)   match e:  Variant:  Variant(v):  (every variant, in order)
opt<T>  /  some(v)  /  none                  match o:  some(v):  none:

types     i32 i64 u32 u64 bool str () list<T> map<K, V> opt<T> S m.S E m.E
caps      Dir Stdout Stderr Stdin Env Clock   (host-granted parameters; never built, stored or compared)
ops       or | and | == != < <= > >= | + - | * / % | not -x try | f() x.f
lists     len push get* set* for         strings   len + split char_at code_at slice to_str parse_i64
maps      {} {k: v} lookup put remove has keys values len   (ordered by key; lookup gives opt<V>)
json      encode_json(v)   let x: T = try decode_json(text)   (strict; fails with InvalidData)
ints      to_i32 to_i64 to_u32 to_u64 checked_add/sub/mul/div/rem
files     read_text write_text list_dir path_exists subdir   (Dir + reads/writes: fs)
terminal  print read_line read_all (Stdout Stderr Stdin + reads/writes: io)   env_var (Env)   now_ms (Clock)
program   pub fn main(out: Stdout, ..., args: list<str>) -> () | err(...)    irq build --bin f.irq prog
errors    Overflow DivisionByZero OutOfBounds InvalidNumber NotFound Denied InvalidPath InvalidData IoError
traps     Overflow DivisionByZero OutOfBounds ContractViolation (StepLimit in interpret)
commands  check check-project fetch run interpret run-project verify fmt fix emit-rust build lsp prompt
```
