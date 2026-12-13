// The playground page: examples, Check, Format and Run, on irq_playground.wasm.
(function () {
  const $ = (id) => document.getElementById(id);
  const source = $("source"), example = $("example"), fnSelect = $("function");
  const args = $("args"), status = $("status"), output = $("output"), printed = $("printed");
  const buttons = ["check", "format", "run"].map($);
  let irq = null;

  function setStatus(text, kind) {
    status.textContent = text;
    status.className = "status" + (kind ? " " + kind : "");
  }

  function show(answer) {
    printed.hidden = true;
    printed.textContent = "";
    if (answer.printed && answer.printed.length) {
      printed.hidden = false;
      printed.textContent = answer.printed.map((p) => p.text).join("");
    }
    if (answer.status === "error" && answer.diagnostics) {
      output.textContent = answer.diagnostics
        .map((d) => {
          const at = d.labels && d.labels[0] ? `line ${d.labels[0].line}, column ${d.labels[0].column}: ` : "";
          return `${d.code} ${at}${d.message}`;
        })
        .join("\n\n") + "\n\n" + JSON.stringify(answer, null, 2);
    } else {
      output.textContent = JSON.stringify(answer, null, 2);
    }
  }

  function fillFunctions(answer) {
    const keep = fnSelect.value;
    fnSelect.textContent = "";
    for (const name of answer.functions || []) {
      const option = document.createElement("option");
      option.textContent = name;
      fnSelect.appendChild(option);
    }
    if ([...fnSelect.options].some((o) => o.value === keep)) fnSelect.value = keep;
  }

  function check() {
    const answer = irq.check(source.value);
    if (answer.status === "ok") {
      fillFunctions(answer);
      setStatus(`OK: module ${answer.module}, ${answer.functions.length} public function(s)`, "ok");
    } else {
      setStatus(`${answer.diagnostics.length} error(s)`, "bad");
    }
    show(answer);
    return answer.status === "ok";
  }

  function run() {
    if (!check()) return;
    const started = performance.now();
    const answer = irq.run(source.value, fnSelect.value, splitArgs(args.value));
    const ms = Math.round(performance.now() - started);
    const kinds = { ok: "ok", err: "bad", trap: "bad", usage_error: "bad" };
    const words = {
      ok: "returned",
      err: `returned the error ${answer.error}`,
      trap: `stopped: ${answer.trap}`,
      usage_error: answer.message,
    };
    setStatus(`${fnSelect.value}: ${words[answer.status] || answer.status} (${ms} ms)`, kinds[answer.status]);
    show(answer);
  }

  function format() {
    const answer = irq.format(source.value);
    if (answer.status === "ok") {
      source.value = answer.source;
      setStatus("Formatted", "ok");
    } else {
      setStatus("Cannot format: fix the errors first", "bad");
      show(answer);
    }
  }

  function pick(index) {
    const chosen = IrqExamples[index];
    source.value = chosen.source;
    args.value = chosen.args;
    check();
    fnSelect.value = chosen.fn;
    output.textContent = "";
    printed.hidden = true;
  }

  IrqExamples.forEach((e, i) => {
    const option = document.createElement("option");
    option.value = String(i);
    option.textContent = e.name;
    example.appendChild(option);
  });
  example.addEventListener("change", () => pick(Number(example.value)));
  $("check").addEventListener("click", check);
  $("format").addEventListener("click", format);
  $("run").addEventListener("click", run);
  source.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") { e.preventDefault(); run(); }
    if (e.key === "Tab") {
      e.preventDefault();
      const at = source.selectionStart;
      source.setRangeText("  ", at, source.selectionEnd, "end");
    }
  });
  buttons.forEach((b) => (b.disabled = true));
  const holder = document.querySelector("[data-wasm]");
  IrqPlayground.load(holder ? holder.getAttribute("data-wasm") : "irq_playground.wasm")
    .then((loaded) => {
      irq = loaded;
      buttons.forEach((b) => (b.disabled = false));
      pick(0);
      setStatus("Ready. Ctrl+Enter runs.", "ok");
    })
    .catch((e) => setStatus("Could not load the compiler: " + e.message, "bad"));
})();
