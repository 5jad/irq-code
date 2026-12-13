// Loads the IRQ playground (irq_playground.wasm) and answers requests:
//   const irq = await IrqPlayground.load("irq_playground.wasm");
//   irq.check(source); irq.format(source); irq.run(source, "greet", ["IRQ"]);
// Each answer is the JSON object the command line prints.
(function (root) {
  async function load(url) {
    const bytes = typeof url === "string" ? await (await fetch(url)).arrayBuffer() : url;
    const { instance } = await WebAssembly.instantiate(bytes, {});
    const wasm = instance.exports;
    const encoder = new TextEncoder();
    const decoder = new TextDecoder();
    function call(request) {
      const input = encoder.encode(JSON.stringify(request));
      const pointer = wasm.irq_alloc(input.length);
      new Uint8Array(wasm.memory.buffer, pointer, input.length).set(input);
      const answer = wasm.irq_handle(pointer, input.length);
      const length = wasm.irq_result_len();
      return JSON.parse(decoder.decode(new Uint8Array(wasm.memory.buffer, answer, length)));
    }
    return {
      check: (source) => call({ op: "check", source }),
      format: (source) => call({ op: "fmt", source }),
      run: (source, fn, args) => call({ op: "run", source, function: fn, args: args || [] }),
    };
  }
  const api = { load };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else root.IrqPlayground = api;
})(typeof self !== "undefined" ? self : this);
