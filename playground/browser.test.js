// Opens playground/dist in Chromium (Playwright), under a strict
// Content-Security-Policy like irq-web's pages, and runs an example by clicking.
// node playground/browser.test.js [screenshot.png]
const http = require("http");
const fs = require("fs");
const path = require("path");
const { chromium } = require("playwright");

const dist = path.join(__dirname, "dist");
const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm" };
const server = http.createServer((req, res) => {
  const file = path.join(dist, req.url === "/" ? "index.html" : req.url.split("?")[0]);
  if (!file.startsWith(dist) || !fs.existsSync(file)) { res.writeHead(404); return res.end(); }
  res.writeHead(200, {
    "Content-Type": types[path.extname(file)] || "application/octet-stream",
    "Content-Security-Policy": "default-src 'none'; style-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'",
  });
  fs.createReadStream(file).pipe(res);
});

server.listen(0, "127.0.0.1", async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const problems = [];
  page.on("pageerror", (e) => problems.push(e.message));
  page.on("console", (m) => m.type() === "error" && problems.push(m.text()));
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => document.getElementById("status").textContent.startsWith("Ready"));
    await page.click("#run");
    let out = await page.textContent("#output");
    if (!out.includes('"Hello, World!"')) throw new Error("hello: " + out);
    await page.selectOption("#example", { label: "Printing" });
    await page.click("#run");
    const printed = await page.textContent("#printed");
    if (printed !== "line 1\nline 2\nline 3\n") throw new Error("printed: " + JSON.stringify(printed));
    await page.selectOption("#example", { label: "Arithmetic never wraps" });
    await page.click("#run");
    if (!(await page.textContent("#status")).includes("stopped: Overflow")) throw new Error(await page.textContent("#status"));
    await page.fill("#source", "mod m\n\npub fn f() -> i64\n  body:\n    return \"text\"\n");
    await page.click("#check");
    out = await page.textContent("#output");
    if (!/line 5/.test(out)) throw new Error("diagnostic: " + out);
    await page.selectOption("#example", { label: "Enums and match" });
    await page.click("#run");
    if (process.argv[2]) await page.screenshot({ path: process.argv[2] });
    if (problems.length) throw new Error("console: " + problems.join("; "));
    console.log("browser: the page loads under a strict CSP, runs, prints, traps and shows diagnostics");
  } catch (e) {
    console.error(e.message);
    process.exitCode = 1;
  } finally {
    await browser.close();
    server.close();
  }
});
