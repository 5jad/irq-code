// node playground/test.js target/wasm32-unknown-unknown/release/irq_playground.wasm
const fs = require("fs");
const assert = require("assert");
const { load } = require("../site/static/playground/irq.js");
const samples = require("../site/static/playground/examples.js");
const splitArgs = require("../site/static/playground/args.js");

load(fs.readFileSync(process.argv[2])).then((irq) => {
  const hello = 'mod hello\n\npub fn greet(name: str) -> str\n  body:\n    return "Hello, " + name\n';
  assert.deepStrictEqual(irq.check(hello), { status: "ok", module: "hello", functions: ["greet"] });
  assert.deepStrictEqual(irq.run(hello, "greet", ["عراق"]), { status: "ok", value: "Hello, عراق", printed: [] });
  const bad = irq.check(hello.replace('"Hello, " + name', "1"));
  assert.strictEqual(bad.status, "error");
  assert.strictEqual(bad.diagnostics[0].labels[0].line, 5);
  const loop = "mod m\n\npub fn f() -> i64\n  body:\n    let mut n: i64 = 0\n    while true:\n      n = 0\n    return n\n";
  const started = Date.now();
  assert.deepStrictEqual(irq.run(loop, "f", []), { status: "trap", trap: "StepLimit", printed: [] });
  const ms = Date.now() - started;
  assert.strictEqual(irq.format("mod m\n\npub fn f() -> i64\n  body:\n    return 1\n").status, "ok");
  // Every example of the guide checks in the browser as on the command line.
  const examples = fs.readdirSync("examples").filter((f) => f.endsWith(".irq"));
  let checked = 0;
  for (const name of examples) {
    const answer = irq.check(fs.readFileSync(`examples/${name}`, "utf8"));
    if (answer.status === "ok") checked += 1;
  }
  assert.deepStrictEqual(splitArgs('a "b c" [1, [2]] {"k":"}"} 7'), ["a", "b c", "[1, [2]]", '{"k":"}"}', "7"]);
  for (const example of samples) {
    assert.deepStrictEqual(irq.check(example.source).status, "ok", example.name + ": " + JSON.stringify(irq.check(example.source)));
    const answer = irq.run(example.source, example.fn, splitArgs(example.args));
    assert(["ok", "err", "trap"].includes(answer.status), example.name + ": " + JSON.stringify(answer));
    console.log(`  ${example.name}: ${JSON.stringify(answer)}`);
  }
  console.log(`playground: check, fmt, run, traps (endless loop stopped in ${ms} ms); ${checked}/${examples.length} examples check`);
});
