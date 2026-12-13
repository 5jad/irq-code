// Splits the arguments box into the command line's arguments: words separated
// by spaces, "quoted text" as one argument, and [..] or {..} JSON as one.
(function (root) {
  function splitArgs(text) {
    const out = [];
    let i = 0;
    while (i < text.length) {
      const c = text[i];
      if (/\s/.test(c)) { i += 1; continue; }
      if (c === '"') {
        let j = i + 1, value = "";
        while (j < text.length && text[j] !== '"') {
          if (text[j] === "\\" && j + 1 < text.length) { value += text[j + 1]; j += 2; } else { value += text[j]; j += 1; }
        }
        out.push(value);
        i = j + 1;
        continue;
      }
      if (c === "[" || c === "{") {
        let depth = 0, j = i, inString = false;
        for (; j < text.length; j += 1) {
          const d = text[j];
          if (inString) { if (d === "\\") j += 1; else if (d === '"') inString = false; continue; }
          if (d === '"') inString = true;
          else if (d === "[" || d === "{") depth += 1;
          else if (d === "]" || d === "}") { depth -= 1; if (depth === 0) break; }
        }
        out.push(text.slice(i, j + 1));
        i = j + 1;
        continue;
      }
      let j = i;
      while (j < text.length && !/\s/.test(text[j])) j += 1;
      out.push(text.slice(i, j));
      i = j;
    }
    return out;
  }
  if (typeof module !== "undefined" && module.exports) module.exports = splitArgs;
  else root.splitArgs = splitArgs;
})(typeof self !== "undefined" ? self : this);
