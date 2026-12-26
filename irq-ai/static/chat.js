// The chat: lists conversations, shows a conversation, sends a question, shows
// the answer word by word as the server streams it, then the stored answer
// with its proof receipt. Text is always set with textContent: nothing a
// model writes becomes HTML.
"use strict";
(() => {
  const $ = (id) => document.getElementById(id);
  const words = $("labels").dataset;
  const list = $("conversations");
  const messages = $("messages");
  const empty = $("empty");
  const form = $("composer");
  const box = $("text");
  const send = $("send");
  const side = $("side");

  const state = { current: null, stream: null, pending: null, busy: false };

  function avatar() {
    const node = el("div", "avatar");
    node.appendChild(el("span", "mark"));
    node.setAttribute("aria-hidden", "true");
    return node;
  }

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  async function api(method, url, body) {
    const options = { method, credentials: "same-origin", headers: { Accept: "application/json" } };
    if (body !== undefined) {
      options.headers["Content-Type"] = "application/json";
      options.body = JSON.stringify(body);
    }
    const response = await fetch(url, options);
    if (response.status === 401) {
      location.href = "/";
      throw new Error("signed out");
    }
    let data = null;
    const type = response.headers.get("Content-Type") || "";
    if (type.includes("application/json")) data = await response.json();
    return { status: response.status, data };
  }

  // A small, safe Markdown: paragraphs, lists, headings, **bold**, `code` and
  // fenced code. An unclosed fence (while the answer is still streaming) runs
  // to the end.
  function inline(parent, text) {
    const parts = text.split(/(\*\*[^*\n]+\*\*|`[^`\n]+`)/g);
    for (const part of parts) {
      if (!part) continue;
      if (part.startsWith("**") && part.endsWith("**") && part.length > 4) {
        parent.appendChild(el("strong", "", part.slice(2, -2)));
      } else if (part.startsWith("`") && part.endsWith("`") && part.length > 2) {
        parent.appendChild(el("code", "", part.slice(1, -1)));
      } else {
        parent.appendChild(document.createTextNode(part));
      }
    }
  }

  function prose(parent, text) {
    let paragraph = [];
    let items = null;
    const flush = () => {
      if (paragraph.length) {
        const p = el("p");
        paragraph.forEach((line, i) => {
          if (i) p.appendChild(el("br"));
          inline(p, line);
        });
        parent.appendChild(p);
        paragraph = [];
      }
      if (items) {
        parent.appendChild(items);
        items = null;
      }
    };
    for (const raw of text.split("\n")) {
      const line = raw.trimEnd();
      const bullet = line.match(/^\s*(?:[-*•]|\d+[.)])\s+(.*)$/);
      const heading = line.match(/^#{1,4}\s+(.*)$/);
      if (!line.trim()) {
        flush();
      } else if (heading) {
        flush();
        const h = el("h3");
        inline(h, heading[1]);
        parent.appendChild(h);
      } else if (bullet) {
        if (paragraph.length) {
          const kept = items;
          items = null;
          flush();
          items = kept;
        }
        if (!items) items = el(/^\s*\d/.test(line) ? "ol" : "ul");
        const li = el("li");
        inline(li, bullet[1]);
        items.appendChild(li);
      } else {
        if (items) flush();
        paragraph.push(line);
      }
    }
    flush();
  }

  function render(node, text) {
    node.replaceChildren();
    const fence = /```([\w-]*)[^\n]*\n?([\s\S]*?)(```|$)/g;
    let last = 0;
    let match;
    while ((match = fence.exec(text)) !== null) {
      if (match.index > last) prose(node, text.slice(last, match.index));
      const pre = el("pre");
      pre.dir = "ltr";
      const code = el("code", match[1] ? "language-" + match[1] : "", match[2].replace(/\n$/, ""));
      pre.appendChild(code);
      node.appendChild(pre);
      last = fence.lastIndex;
      if (match[0].length === 0) break;
    }
    if (last < text.length) prose(node, text.slice(last));
  }

  function receiptNode(json) {
    let r;
    try {
      r = JSON.parse(json);
    } catch {
      return null;
    }
    const card = el("section", "receipt");
    const head = el("div", "receipt-head");
    head.appendChild(el("span", "", words.receipt));
    let seal = "✓";
    let sealClass = "seal";
    // ✓ checked, ran and proved; ~ ran but not every contract proved; ✗ failed.
    if (r.check !== "ok" || r.run !== "ok" || r.verify === "refuted") {
      seal = "✗";
      sealClass += " failed";
    } else if (r.verify !== "proved") {
      seal = "~";
      sealClass += " partial";
    }
    head.appendChild(el("span", sealClass, seal));
    card.appendChild(head);

    const rows = el("ul");
    const row = (kind, text, value) => {
      const li = el("li", kind, text);
      if (value !== undefined) {
        li.appendChild(document.createTextNode(": "));
        li.appendChild(el("span", "value", value));
      }
      rows.appendChild(li);
    };
    if (r.repaired) row("maybe", words.repaired);
    row(r.check === "ok" ? "ok" : "bad", r.check === "ok" ? words.checked : words.checkFailed);
    if (r.check === "ok") {
      if (r.run === "ok") row("ok", words.ran, r.value);
      else row("bad", words.runFailed, r.value ? r.run + " " + r.value : r.run);
      if (r.verify === "proved") row("ok", words.proved + " (" + r.proved + ")");
      else if (r.verify === "refuted") row("bad", words.refuted);
      else if (r.verify === "unavailable") row("maybe", words.noSolver);
      else if (r.verify === "no_contracts") row("maybe", words.noContracts);
      else row("maybe", words.unproved + " (" + r.unproved + ")");
    }
    card.appendChild(rows);

    const details = el("details");
    details.appendChild(el("summary", "", words.source));
    const pre = el("pre");
    pre.dir = "ltr";
    pre.appendChild(el("code", "language-irq", r.source));
    details.appendChild(pre);
    card.appendChild(details);
    return card;
  }

  function messageNode(message) {
    const node = el("article", "message " + message.role);
    if (message.role === "user") {
      node.appendChild(el("div", "content", message.content));
      return node;
    }
    node.appendChild(avatar());
    const body = el("div", "body");
    const content = el("div", "content");
    render(content, message.content);
    body.appendChild(content);
    if (message.receipt) {
      const receipt = receiptNode(message.receipt);
      if (receipt) body.appendChild(receipt);
    }
    const tools = el("div", "tools");
    const copy = el("button", "", words.copy);
    copy.type = "button";
    copy.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(message.content);
        copy.textContent = words.copied;
        setTimeout(() => (copy.textContent = words.copy), 1500);
      } catch {
        /* the browser refused; nothing to do */
      }
    });
    tools.appendChild(copy);
    body.appendChild(tools);
    node.appendChild(body);
    return node;
  }

  function scrollDown() {
    messages.scrollTop = messages.scrollHeight;
  }

  function showEmpty(yes) {
    empty.hidden = !yes;
  }

  async function loadList() {
    const { status, data } = await api("GET", "/chat/conversations");
    if (status !== 200) return;
    list.replaceChildren();
    for (const c of data) list.appendChild(listItem(c));
  }

  function listItem(c) {
    const item = el("div", "conversation");
    item.dataset.id = String(c.id);
    if (state.current === c.id) item.classList.add("current");
    const open = el("button", "open", c.title);
    open.type = "button";
    open.title = c.title;
    open.addEventListener("click", () => {
      side.classList.remove("open");
      select(c.id);
    });
    const remove = el("button", "remove", "×");
    remove.type = "button";
    remove.title = words.delete;
    remove.setAttribute("aria-label", words.delete + ": " + c.title);
    remove.addEventListener("click", async () => {
      const { status } = await api("DELETE", "/chat/conversations/" + c.id);
      if (status === 204) {
        item.remove();
        if (state.current === c.id) reset();
      }
    });
    item.append(open, remove);
    return item;
  }

  function markCurrent() {
    for (const item of list.children) {
      item.classList.toggle("current", item.dataset.id === String(state.current));
    }
  }

  function closeStream() {
    if (state.stream) state.stream.close();
    state.stream = null;
  }

  // Opens the conversation's stream; resolves once it is listening, so no
  // word of the next answer is missed.
  function listen(id) {
    closeStream();
    return new Promise((resolve) => {
      const stream = new EventSource("/chat/conversations/" + id + "/events");
      state.stream = stream;
      const done = setTimeout(resolve, 2000);
      stream.onopen = () => {
        clearTimeout(done);
        resolve();
      };
      stream.onmessage = (event) => {
        const pending = state.pending;
        if (!pending || pending.id !== id) return;
        pending.text += event.data;
        pending.content.classList.add("streaming");
        render(pending.content, pending.text);
        scrollDown();
      };
    });
  }

  async function select(id) {
    state.current = id;
    markCurrent();
    const { status, data } = await api("GET", "/chat/conversations/" + id);
    if (status !== 200) {
      reset();
      return;
    }
    messages.replaceChildren();
    for (const m of data.messages) messages.appendChild(messageNode(m));
    showEmpty(data.messages.length === 0);
    scrollDown();
    await listen(id);
    box.focus();
  }

  function reset() {
    closeStream();
    state.current = null;
    messages.replaceChildren();
    showEmpty(true);
    markCurrent();
    box.focus();
  }

  function errorText(status, data) {
    const name = data && data.error;
    if (status === 429 || name === "TooManyMessages") return words.errorLimit;
    if (status === 502 || name === "ModelUnavailable") return words.errorModel;
    return words.error;
  }

  async function ask(text) {
    if (state.busy || !text.trim()) return;
    state.busy = true;
    send.disabled = true;
    try {
      if (state.current === null) {
        const { status, data } = await api("POST", "/chat/conversations", { title: text });
        if (status !== 200) throw new Error(errorText(status, data));
        state.current = data.id;
        list.prepend(listItem(data));
        markCurrent();
        await listen(data.id);
      }
      const id = state.current;
      showEmpty(false);
      messages.appendChild(messageNode({ role: "user", content: text }));
      const shell = el("article", "message assistant");
      shell.appendChild(avatar());
      const body = el("div", "body");
      const content = el("div", "content");
      content.appendChild(el("span", "thinking", words.thinking));
      body.appendChild(content);
      shell.appendChild(body);
      messages.appendChild(shell);
      scrollDown();
      state.pending = { id, text: "", content };

      const { status, data } = await api("POST", "/chat/conversations/" + id + "/messages", { text });
      state.pending = null;
      if (status === 200) {
        shell.replaceWith(messageNode(data.answer));
      } else {
        content.classList.remove("streaming");
        content.classList.add("error");
        content.textContent = errorText(status, data);
      }
      scrollDown();
    } catch (error) {
      state.pending = null;
      const failed = el("article", "message assistant");
      failed.appendChild(avatar());
      failed.appendChild(el("div", "content error", error.message || words.error));
      messages.appendChild(failed);
    } finally {
      state.busy = false;
      send.disabled = false;
      box.focus();
    }
  }

  function grow() {
    box.style.height = "auto";
    box.style.height = Math.min(box.scrollHeight, 192) + "px";
  }

  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const text = box.value;
    if (!text.trim()) return;
    box.value = "";
    grow();
    ask(text);
  });

  box.addEventListener("input", grow);
  box.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
      event.preventDefault();
      form.requestSubmit();
    }
  });

  for (const button of document.querySelectorAll(".suggestion")) {
    button.addEventListener("click", () => ask(button.textContent));
  }

  $("new-chat").addEventListener("click", () => {
    side.classList.remove("open");
    reset();
  });

  $("menu").addEventListener("click", () => side.classList.toggle("open"));

  loadList();
  box.focus();
})();
