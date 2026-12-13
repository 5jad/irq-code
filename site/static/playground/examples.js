// The playground's examples: each runs as given (playground/test.js checks it).
(function (root) {
  const examples = [
    {
      name: "Hello",
      fn: "greet",
      args: "World",
      source: `mod hello

pub fn greet(name: str) -> str
  body:
    return "Hello, " + name + "!"
`,
    },
    {
      name: "Errors are part of the type",
      fn: "parse_digit",
      args: "x",
      source: `mod digits

# A call that can fail returns its errors in its type; the caller must handle
# them with \`try\` or \`match\`.
pub fn parse_digit(text: str) -> u32 | err(NotADigit, Empty)
  body:
    if len(text) == 0:
      return err(Empty)
    let digits: list<str> = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"]
    let mut value: u32 = 0
    for d in digits:
      if d == text:
        return ok(value)
      value = value + 1
    return err(NotADigit)
`,
    },
    {
      name: "Arithmetic never wraps",
      fn: "average",
      args: "[9223372036854775807, 1]",
      source: `mod numbers

# Overflow stops the program with a trap instead of a wrong answer.
# A conversion that can lose data is an error to handle, too.
pub fn average(values: list<i64>) -> i64 | err(Overflow)
  requires: len(values) > 0
  body:
    let count: i64 = try to_i64(len(values))
    let mut total: i64 = 0
    for v in values:
      total = total + v
    return ok(total / count)
`,
    },
    {
      name: "Contracts",
      fn: "clamp",
      args: "15 0 10",
      source: `mod contracts

# \`requires\` and \`ensures\` run on every call; \`irq verify\` proves them for
# every input.
pub fn clamp(value: i64, low: i64, high: i64) -> i64
  requires: low <= high
  ensures: result >= low and result <= high
  body:
    if value < low:
      return low
    if value > high:
      return high
    return value
`,
    },
    {
      name: "Enums and match",
      fn: "area",
      args: '{"Rect":{"width":3,"height":4}}',
      source: `mod shapes

pub enum Shape
  Square(side: i64)
  Rect(width: i64, height: i64)
  Empty

# A match lists every variant, or the checker names the one that is missing.
pub fn area(shape: Shape) -> i64
  body:
    match shape:
      Square(s):
        return s.side * s.side
      Rect(r):
        return r.width * r.height
      Empty:
        return 0
`,
    },
    {
      name: "Lists and closures",
      fn: "long_words",
      args: "sun moonlight river a",
      source: `mod words

pub fn long_words(words: list<str>) -> list<str>
  body:
    return sort(filter(words, w => len(w) > 3))
`,
    },
    {
      name: "Printing",
      fn: "main",
      args: "",
      source: `mod count

# Output goes through a capability the host hands in: no ambient IO.
pub fn main(out: Stdout) -> () | err(IoError)
  writes: io
  body:
    for i in range(1, 4):
      try print(out, "line " + to_str(i) + "\\n")
    return ok(())
`,
    },
  ];
  if (typeof module !== "undefined" && module.exports) module.exports = examples;
  else root.IrqExamples = examples;
})(typeof self !== "undefined" ? self : this);
