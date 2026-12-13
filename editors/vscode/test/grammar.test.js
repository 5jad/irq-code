// Checks the TextMate grammar with the engine VS Code uses: chosen lines get
// the right scopes, and no line of the repository's .irq files leaves a string
// open (IRQ strings end on their line). Run: npm test
const fs = require("fs");
const path = require("path");
const assert = require("assert");
const oniguruma = require("vscode-oniguruma");
const textmate = require("vscode-textmate");

const wasm = fs.readFileSync(require.resolve("vscode-oniguruma/release/onig.wasm")).buffer;
const onig = oniguruma.loadWASM(wasm).then(() => ({
  createOnigScanner: (patterns) => new oniguruma.OnigScanner(patterns),
  createOnigString: (s) => new oniguruma.OnigString(s),
}));
const registry = new textmate.Registry({
  onigLib: onig,
  loadGrammar: async () =>
    textmate.parseRawGrammar(
      fs.readFileSync(path.join(__dirname, "../syntaxes/irq.tmLanguage.json"), "utf8"),
      "irq.tmLanguage.json"
    ),
});

function scopesOf(grammar, line) {
  const { tokens } = grammar.tokenizeLine(line, textmate.INITIAL);
  return tokens.map((t) => [line.slice(t.startIndex, t.endIndex), t.scopes[t.scopes.length - 1]]);
}

function scope(grammar, line, text) {
  const found = scopesOf(grammar, line).find(([t]) => t.trim() === text);
  assert(found, `${text} in ${line}: ${JSON.stringify(scopesOf(grammar, line))}`);
  return found[1];
}

function irqFiles(dir, out) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (["node_modules", "target", ".git"].includes(entry.name)) continue;
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) irqFiles(full, out);
    else if (entry.name.endsWith(".irq")) out.push(full);
  }
  return out;
}

registry.loadGrammar("source.irq").then((g) => {
  const cases = [
    ["pub fn add(db: Db, total: u64) -> Order | err(DbError)", "add", "entity.name.function.irq"],
    ["pub fn add(db: Db, total: u64) -> Order | err(DbError)", "u64", "support.type.primitive.irq"],
    ["pub fn add(db: Db, total: u64) -> Order | err(DbError)", "Order", "entity.name.type.irq"],
    ["pub struct Order", "Order", "entity.name.type.irq"],
    ["type Email = str", "Email", "entity.name.type.irq"],
    ["  auth: role(admin)", "auth", "keyword.other.section.irq"],
    ["  body:", "body", "keyword.other.section.irq"],
    ["    let mut n: i64 = 42 # a count", "# a count", "comment.line.number-sign.irq"],
    ["    let mut n: i64 = 42 # a count", "42", "constant.numeric.irq"],
    ["    let mut n: i64 = 42 # a count", "mut", "storage.modifier.irq"],
    ['    return "a \\"b\\" # not a comment"', "# not a comment", "string.quoted.double.irq"],
    ["    if a and not b:", "not", "keyword.operator.logical.irq"],
    ["    let t: str = try title(text)", "try", "keyword.control.irq"],
    ["    let t: str = try title(text)", "title", "entity.name.function.call.irq"],
    ['test "a title is short"', "test", "keyword.other.test.irq"],
    ["use shared as s", "shared", "entity.name.namespace.irq"],
  ];
  for (const [line, text, want] of cases) {
    assert.strictEqual(scope(g, line, text), want, `${text} in ${line}`);
  }
  const root = path.join(__dirname, "../../..");
  const files = irqFiles(root, []);
  let lines = 0;
  for (const file of files) {
    let stack = textmate.INITIAL;
    fs.readFileSync(file, "utf8").split("\n").forEach((line, i) => {
      stack = g.tokenizeLine(line, stack).ruleStack;
      assert(stack === textmate.INITIAL || stack.depth === 1, `${file}:${i + 1} leaves a string open`);
      lines += 1;
    });
  }
  console.log(`${cases.length} scope cases; ${files.length} .irq files (${lines} lines) end every string`);
});
