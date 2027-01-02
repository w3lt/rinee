// End-to-end tests for the editing surface, driving headless Chrome over
// the DevTools protocol (no dependencies; needs Node 22+).
//
//   trunk serve            # in one terminal (or trunk build)
//   node e2e/run.mjs       # in another
//
// The tests run against a copy of dist/ taken once the build has settled,
// so a rebuild while they run can't change the app under them.
//
// Environment: RINEE_URL (test a running server instead of dist/), CHROME
// (path to the Chrome binary), SCREENSHOT (path to save a screenshot of
// the sample), PERF and PERF_TABLE (time typing in a long
// document or table; see below).

import { spawn } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";

/** The newest modification time under `dir`, in ms. */
function newest(dir) {
  let t = 0;
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    t = Math.max(t, e.isDirectory() ? newest(p) : statSync(p).mtimeMs);
  }
  return t;
}

/** Serves a copy of dist/ once it is complete and has been still for 2s. */
async function serveDist() {
  const dist = fileURLToPath(new URL("../dist", import.meta.url));
  const complete = () => {
    if (!existsSync(join(dist, "index.html"))) return false;
    const html = readFileSync(join(dist, "index.html"), "utf8");
    const refs = [...html.matchAll(/(?:href|src)="\/([^"?#]+)"/g)].map((m) => m[1]);
    return refs.every((r) => existsSync(join(dist, r)));
  };
  for (let i = 0; ; i++) {
    if (existsSync(dist) && complete() && Date.now() - newest(dist) > 2000) break;
    if (i > 600) throw new Error("dist/ never settled: run trunk build or trunk serve");
    await new Promise((r) => setTimeout(r, 1000));
  }
  const root = mkdtempSync(join(tmpdir(), "rinee-dist-"));
  cpSync(dist, root, { recursive: true });
  const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".css": "text/css" };
  const server = createServer((req, res) => {
    let path = decodeURIComponent(new URL(req.url, "http://x").pathname);
    if (path.endsWith("/")) path += "index.html";
    const file = join(root, path);
    if (!file.startsWith(root) || !existsSync(file) || statSync(file).isDirectory()) {
      res.writeHead(404);
      return res.end();
    }
    res.writeHead(200, { "content-type": types[extname(file)] ?? "application/octet-stream" });
    res.end(readFileSync(file));
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  return {
    url: `http://127.0.0.1:${server.address().port}`,
    close: () => {
      server.close();
      rmSync(root, { recursive: true, force: true });
    },
  };
}

const served = process.env.RINEE_URL ? null : await serveDist();
const URL_ = process.env.RINEE_URL ?? served.url;
const CHROME =
  process.env.CHROME ??
  (process.platform === "darwin"
    ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
    : "google-chrome");

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const profile = mkdtempSync(join(tmpdir(), "rinee-e2e-"));
const chrome = spawn(
  CHROME,
  [
    "--headless=new",
    // A free port, which Chrome writes to DevToolsActivePort in the profile.
    "--remote-debugging-port=0",
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--window-size=1100,900",
    // CI runners lack the user namespaces Chrome's sandbox needs.
    ...(process.env.CI ? ["--no-sandbox"] : []),
    "about:blank",
  ],
  { stdio: "ignore" },
);

// A cold CI runner can take a while to start Chrome.
let chromeExit = null;
chrome.on("exit", (code, signal) => (chromeExit = signal ?? code));
async function connect() {
  const portFile = join(profile, "DevToolsActivePort");
  for (let i = 0; i < 600 && chromeExit === null; i++) {
    try {
      const port = readFileSync(portFile, "utf8").split("\n")[0];
      const res = await fetch(`http://127.0.0.1:${port}/json/list`);
      const pages = await res.json();
      const page = pages.find((p) => p.type === "page");
      if (page) return page.webSocketDebuggerUrl;
    } catch {}
    await sleep(100);
  }
  throw new Error(chromeExit === null ? "Chrome did not start within 60s" : `Chrome exited (${chromeExit})`);
}

const ws = new WebSocket(await connect());
await new Promise((r) => ws.addEventListener("open", r, { once: true }));
let nextId = 1;
const pending = new Map();
ws.addEventListener("message", (m) => {
  const msg = JSON.parse(m.data);
  if (msg.id && pending.has(msg.id)) {
    const { resolve, reject } = pending.get(msg.id);
    pending.delete(msg.id);
    msg.error ? reject(new Error(msg.error.message)) : resolve(msg.result);
  }
});
const send = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const id = nextId++;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });

async function evaluate(expression) {
  const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? "evaluation failed");
  return r.result.value;
}

// `value` as a JavaScript literal to put into code for `evaluate`, with the
// characters that could end a surrounding script or string escaped.
const literal = (value) =>
  JSON.stringify(value).replace(/[<>/\u2028\u2029]/g, (c) => String.raw`\u${c.codePointAt(0).toString(16).padStart(4, "0")}`);

const KEYS = {
  Enter: { code: "Enter", keyCode: 13, text: "\r" },
  Backspace: { code: "Backspace", keyCode: 8 },
  Delete: { code: "Delete", keyCode: 46 },
  Tab: { code: "Tab", keyCode: 9 },
  ArrowLeft: { code: "ArrowLeft", keyCode: 37 },
  ArrowUp: { code: "ArrowUp", keyCode: 38 },
  ArrowRight: { code: "ArrowRight", keyCode: 39 },
  ArrowDown: { code: "ArrowDown", keyCode: 40 },
  Home: { code: "Home", keyCode: 36 },
  End: { code: "End", keyCode: 35 },
  Escape: { code: "Escape", keyCode: 27 },
  a: { code: "KeyA", keyCode: 65 },
  f: { code: "KeyF", keyCode: 70 },
  g: { code: "KeyG", keyCode: 71 },
  k: { code: "KeyK", keyCode: 75 },
  x: { code: "KeyX", keyCode: 88 },
  y: { code: "KeyY", keyCode: 89 },
  z: { code: "KeyZ", keyCode: 90 },
  o: { code: "KeyO", keyCode: 79 },
  t: { code: "KeyT", keyCode: 84 },
  u: { code: "KeyU", keyCode: 85 },
  "=": { code: "Equal", keyCode: 187 },
  "0": { code: "Digit0", keyCode: 48 },
};

/** `commands` are the macOS editing commands the key stands for, which
 * Chrome needs spelled out for keys sent this way (e.g. ⌘↑). */
async function key(name, { shift = false, alt = false, cmd = false, ctrl = false, commands } = {}) {
  const k = KEYS[name];
  const modifiers =
    (shift ? 8 : 0) | (alt ? 1 : 0) | (ctrl ? 2 : 0) | (cmd ? (process.platform === "darwin" ? 4 : 2) : 0);
  const base = { key: name, code: k.code, windowsVirtualKeyCode: k.keyCode, modifiers };
  await send("Input.dispatchKeyEvent", {
    type: "keyDown",
    ...base,
    text: shift && name === "Enter" ? "\r" : k.text,
    ...(commands && { commands }),
  });
  await send("Input.dispatchKeyEvent", { type: "keyUp", ...base });
  await sleep(10);
}

async function type(text) {
  for (const ch of text) {
    if (ch === "\n") await key("Enter");
    else await send("Input.insertText", { text: ch });
  }
  await sleep(10);
}

const state = async () => ({
  text: await evaluate("wasmBindings.rinee_text()"),
  sel: await evaluate("Array.from(wasmBindings.rinee_selection())"),
});

async function load(text, caret = text.length, end = caret) {
  await evaluate(`wasmBindings.rinee_load(${JSON.stringify(text)})`);
  await evaluate(`wasmBindings.rinee_select(${caret}, ${end})`);
  await sleep(30);
}

/** Text with `‸` (or `|` when there is no `‸`) marking the caret, e.g.
 * "ab|c", or two markers around a selection; offsets are UTF-8. */
function parse(marked) {
  const m = marked.includes("‸") ? "‸" : "|";
  const parts = marked.split(m);
  const a = Buffer.byteLength(parts[0]);
  const b = parts.length > 2 ? a + Buffer.byteLength(parts[1]) : a;
  return { text: parts.join(""), caret: a, end: b };
}

/** Shows a UTF-8 selection in text. */
function mark(text, [a, b], marker = "|") {
  const bytes = Buffer.from(text);
  const [lo, hi] = [Math.min(a, b), Math.max(a, b)];
  const inner = lo === hi ? marker : marker + bytes.subarray(lo, hi).toString() + marker;
  return bytes.subarray(0, lo).toString() + inner + bytes.subarray(hi).toString();
}

const results = [];
async function test(name, start, steps, expected) {
  const s = parse(start);
  await load(s.text, s.caret, s.end);
  let error = null;
  try {
    await steps();
  } catch (e) {
    error = e;
  }
  await sleep(30);
  const got = await state();
  const exp = parse(expected);
  const [lo, hi] = [Math.min(...got.sel), Math.max(...got.sel)];
  const ok = !error && got.text === exp.text && lo === exp.caret && hi === exp.end;
  results.push(ok);
  if (ok) {
    console.log(`  ok  ${name}`);
  } else {
    const shown = mark(got.text, got.sel, expected.includes("‸") ? "‸" : "|");
    console.log(`FAIL  ${name}\n      expected ${JSON.stringify(expected)}\n      got      ${JSON.stringify(shown)} sel=${got.sel}${error ? `\n      error ${error.message}` : ""}`);
  }
}

try {
  await send("Page.enable");
  await send("Runtime.enable");
  // Light, whatever the system's appearance (which may turn dark at
  // evening): tests that change it put this back.
  const LIGHT = [{ name: "prefers-color-scheme", value: "light" }];
  await send("Emulation.setEmulatedMedia", { features: LIGHT });
  // The served page asks `trunk serve` to reload it on every rebuild.
  await send("Network.enable");
  await send("Network.setBlockedURLs", { urls: ["*/.well-known/trunk/ws*"] });
  await send("Page.navigate", { url: URL_ });
  for (let i = 0; i < 100; i++) {
    const ready = await evaluate("typeof wasmBindings !== 'undefined' && !!document.querySelector('.editor .b')").catch(() => false);
    if (ready) break;
    await sleep(100);
  }
  await evaluate("document.querySelector('.editor').focus()");

  // PERF=2000 times typing in a document of that many sections (a heading
  // and a paragraph each); the time includes one frame and a DevTools
  // round trip, about 17 ms.
  const timeTyping = async (name, text, caret) => {
    let t = Date.now();
    await load(text, caret);
    const loadMs = Date.now() - t;
    const times = [];
    for (let i = 0; i < 20; i++) {
      t = performance.now();
      await send("Input.insertText", { text: "x" });
      await evaluate("new Promise(r => requestAnimationFrame(() => r()))");
      times.push(performance.now() - t);
    }
    times.sort((a, b) => a - b);
    console.log(`${name} load ${loadMs}ms, keystroke median ${times[10].toFixed(1)}ms, max ${times[19].toFixed(1)}ms`);
  };
  if (process.env.PERF) {
    const big = Array.from({ length: Number(process.env.PERF) }, (_, i) => `## Part ${i}\n\nParagraph ${i} with **bold**, $x^${i}$ and a [link](u).`).join("\n\n");
    await timeTyping("PERF", big, big.indexOf("Paragraph 1000") + 5);
  }
  // PERF_TABLE=500 times typing in the middle of a table of that many rows of
  // six cells.
  if (process.env.PERF_TABLE) {
    const rows = Number(process.env.PERF_TABLE);
    const row = (_, i) => `@row(r${i}; ${i}; **b**; $x$; some words; end)`;
    const table = ["@table()", "@header(a; b; c; d; e; f)", ...Array.from({ length: rows }, row), "@end(table)", "", "End"].join("\n");
    await timeTyping("PERF_TABLE", table, table.indexOf(`@row(r${rows >> 1};`) + 6);
  }

  console.log("typing");
  await test("an empty document invites writing", "|", async () => {
    const placeholder = "getComputedStyle(document.querySelector('.editor'), '::before').content";
    if ((await evaluate(placeholder)) !== '"Start writing…"') throw new Error("no placeholder");
    await type("a");
    if ((await evaluate(placeholder)) !== "none") throw new Error("placeholder stays");
  }, "a|");
  await test("types into an empty document", "|", () => type("hello"), "hello|");
  await test("types unicode", "|", () => type("héllo 世界 😀"), "héllo 世界 😀|");
  await test("types inside a word", "ab|cd", () => type("X"), "abX|cd");
  await test("types after bold", "a **b**|", () => type("c"), "a **b**c|");
  await test("typing ~ twice over a selection strikes it", "a |word| b", () => type("~~"), "a ~~|word|~~ b");
  await test("⌘U writes nothing: Rin has no underline", "a |word| b", () => key("u", { cmd: true }), "a |word| b");
  await test("types inside bold", "a **b|**", () => type("c"), "a **bc|**");
  await test("backspace", "abc|", () => key("Backspace"), "ab|");
  await test("backspace emoji", "a😀|", () => key("Backspace"), "a|");
  await test("deleting all of a bold word's text takes its markers", "one two **|three|**", () => key("Backspace"), "one two |");
  await test("cutting all of a bold word's text takes its markers", "one **|three|** two", () => key("x", { cmd: true, commands: ["Cut"] }), "one | two");
  if (process.platform === "darwin") {
    await test("ctrl+k deletes to the end of the line and ctrl+y puts it back", "ab‸ **cd** ef\nnext", async () => {
      await key("k", { ctrl: true });
      await key("ArrowDown", { cmd: true, commands: ["MoveToEndOfDocument"] });
      await key("y", { ctrl: true });
    }, "ab\nnext **cd** ef‸");
  }
  await test("deleting a line takes the markers of what it empties", "a\n\none **two**|", () => key("Backspace", { cmd: true, commands: ["DeleteToBeginningOfLine"] }), "a\n\n|");
  await test("delete forward", "a|bc", () => key("Delete"), "a|c");

  console.log("input methods");
  // Composing as an input method does: the marked text is replaced as keys
  // come, then committed.
  const compose = async (...steps) => {
    for (const t of steps.slice(0, -1)) {
      await send("Input.imeSetComposition", { text: t, selectionStart: t.length, selectionEnd: t.length });
      await sleep(20);
    }
    await send("Input.insertText", { text: steps[steps.length - 1] });
    await sleep(30);
  };
  await test("a Vietnamese word composed with Telex", "Ti|", () => compose("ê", "ên", "ếng", "ếng"), "Tiếng|");
  await test("Japanese kana committed as kanji", "a |b", () => compose("に", "にほ", "にほん", "日本"), "a 日本|b");
  await test("composing inside bold text", "**bo|ld**", () => compose("ư", "ươ", "ươ"), "**boươ|ld**");
  await test("composing at the end of bold text", "**bold|**", () => compose("ă", "ắ", "ắ"), "**boldắ|**");
  await test("composing over a selection replaces it", "a |bc| d", () => compose("か", "かな", "仮名"), "a 仮名| d");
  await test("a button released while composing keeps what is composed", "a |b", async () => {
    await send("Input.imeSetComposition", { text: "にほ", selectionStart: 2, selectionEnd: 2 });
    await sleep(20);
    await evaluate("document.dispatchEvent(new MouseEvent('mouseup', { bubbles: true }))");
    await sleep(20);
    await send("Input.insertText", { text: "日本" });
    await sleep(30);
  }, "a 日本|b");
  await test("a paste while composing waits for what is composed", "a |b", async () => {
    await send("Input.imeSetComposition", { text: "にほ", selectionStart: 2, selectionEnd: 2 });
    await sleep(20);
    await evaluate(`(() => {
      const dt = new DataTransfer();
      dt.setData("text/plain", "pasted");
      document.querySelector(".editor").dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    })()`);
    await sleep(20);
    await send("Input.insertText", { text: "日本" });
    await sleep(30);
  }, "a 日本|b");

  console.log("enter");
  await test("enter makes a paragraph", "one|", () => key("Enter"), "one\n\n|");
  await test("enter then type", "one|", async () => { await key("Enter"); await type("two"); }, "one\n\ntwo|");
  await test("enter continues a list", "- a|", async () => { await key("Enter"); await type("b"); }, "- a\n- b|");
  await test("enter ends an empty item", "- a\n- |", () => key("Enter"), "- a\n|");
  await test("enter numbers items", "1. a|", async () => { await key("Enter"); await type("b"); }, "1. a\n2. b|");
  await test("shift+enter breaks a line", "a|", () => key("Enter", { shift: true }), "a\\\n|");
  await test("enter in a table starts a line", "@table()\n@header(a)‸\n@end(table)", async () => { await key("Enter"); await type("@row(1)"); }, "@table()\n@header(a)\n@row(1)‸\n@end(table)");
  await test("enter in code", "@code()\nx|\n@end(code)", async () => { await key("Enter"); await type("y"); }, "@code()\nx\ny|\n@end(code)");
  await test("enter closes a formula typed", "|", async () => { await type("@math()\nx"); }, "@math()\nx|\n@end(math)");
  await test("enter closes a callout typed", "|", async () => { await type("@callout(note)\nx"); }, "@callout(note)\nx|\n@end(callout)");
  await test("enter closes a code block typed", "|", async () => { await type("@code(py\nx"); }, "@code(py)\nx|\n@end(code)");
  await test("shift+enter after an opener closes nothing", "@math()|", () => key("Enter", { shift: true }), "@math()\n|");
  {
    const input = (inputType) => evaluate(`document.querySelector(".editor").dispatchEvent(new InputEvent("beforeinput", { inputType: "${inputType}", bubbles: true, cancelable: true }))`);
    await test("a new paragraph after an opener closes it", "@math()|", () => input("insertParagraph"), "@math()\n|\n@end(math)");
    await test("a line break after an opener closes nothing", "@math()|", () => input("insertLineBreak"), "@math()\n|");
  }

  console.log("lists");
  await test("tab doesn't nest an item", "- a\n- b|", () => key("Tab"), "- a\n- b|");
  await test("shift+enter in an item does nothing", "- a|", () => key("Enter", { shift: true }), "- a|");

  console.log("caret movement");
  await test("left over hidden markers", "**ab**|", async () => { await key("ArrowLeft"); await type("X"); }, "**ab*X|*");
  await test("left into bold stops outside its markers", "x **ab** y|", async () => { for (let i = 0; i < 2; i++) await key("ArrowLeft"); await type("Z"); }, "x **ab**Z| y");
  await test("right into bold stops outside its markers", "x| **ab** y", async () => { await key("ArrowRight"); await type("Z"); }, "x Z|**ab** y");
  await test("right walks through revealed markers", "x| **ab** y", async () => { for (let i = 0; i < 3; i++) await key("ArrowRight"); await type("Z"); }, "x **Z|ab** y");
  await test("fast keys walk through revealed markers too", "x| **ab** y", async () => {
    // No pause between presses: each can arrive before the previous move's selectionchange.
    const k = KEYS.ArrowRight;
    const base = { key: "ArrowRight", code: k.code, windowsVirtualKeyCode: k.keyCode };
    await Promise.all([0, 1, 2].flatMap(() => [
      send("Input.dispatchKeyEvent", { type: "keyDown", ...base }),
      send("Input.dispatchKeyEvent", { type: "keyUp", ...base }),
    ]));
    await sleep(30);
    await type("Z");
  }, "x **Z|ab** y");
  await test("down to next paragraph", "ab|\n\ncd", async () => { await key("ArrowDown"); await key("ArrowDown"); await type("X"); }, "ab\n\ncdX|");
  await test("up to blank line", "ab\n\ncd|", async () => { await key("ArrowUp"); await type("X"); }, "ab\nX|\ncd");

  console.log("formatting");
  await test("undo typing", "|", async () => { await type("abc"); await evaluate("document.execCommand('undo')"); }, "abc|");

  console.log("blocks");
  await test("types in heading", "# Ti|", () => type("tle"), "# Title|");
  await test("types after math", "$x$|", () => type(" y"), "$x$ y|");
  await test("types in a table's cell", "@table()\n@header(a)\n@row(1‸)\n@end(table)", () => type("2"), "@table()\n@header(a)\n@row(12‸)\n@end(table)");
  // Outside the app the shortcut is the page's own.
  const editSource = () => key("t", { cmd: true, alt: true });
  await test("⌥⌘T shows a table's source, and draws it again", "@table()\n@header(a)\n@row(1‸)\n@end(table)", async () => {
    const drawn = "document.querySelectorAll('.w.table.cells').length";
    await editSource();
    if ((await evaluate(drawn)) !== 0) throw new Error("still drawn");
    await editSource();
    if ((await evaluate(drawn)) !== 1) throw new Error("not drawn again");
    await editSource();
    await type(";");
  }, "@table()\n@header(a)\n@row(1;‸)\n@end(table)");
  await test("types in callout", "@callout(note)\nab|\n@end(callout)", () => type("c"), "@callout(note)\nabc|\n@end(callout)");
  await test("types in a callout's title", "@callout(note)\n@title(T|)\nab\n@end(callout)", () => type("i"), "@callout(note)\n@title(Ti|)\nab\n@end(callout)");
  await test("pasting a URL over a selection links it", "See ‸the report‸ now", async () => {
    await evaluate(`(() => {
      const dt = new DataTransfer();
      dt.setData("text/plain", "https://example.com/r");
      document.querySelector(".editor").dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    })()`);
  }, "See [the report](https://example.com/r)‸ now");
  const pasteHtml = (html, plain) => evaluate(`(() => {
      const dt = new DataTransfer();
      dt.setData("text/html", ${JSON.stringify(html)});
      dt.setData("text/plain", ${JSON.stringify(plain)});
      document.querySelector(".editor").dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
    })()`);
  await test("pasted formatting pastes as its text", "Notes\n\n‸", async () => {
    await pasteHtml("<h2>Plan</h2><p>Ship <b>today</b>.</p>", "Plan\nShip today.");
  }, "Notes\n\nPlan\nShip today.‸");
  // A real ⌘-click (Ctrl elsewhere), held a moment, on the middle of the
  // element matching `sel`.
  const cmdClick = async (sel) => {
    const [x, y] = await evaluate(`(() => { const r = document.querySelector(${literal(sel)}).getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; })()`);
    const modifiers = process.platform === "darwin" ? 4 : 2;
    const mouse = (type, buttons) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons, clickCount: 1, modifiers });
    await mouse("mousePressed", 1);
    await sleep(30);
    await mouse("mouseReleased", 0);
  };
  await test("cmd-clicking a #link goes to its heading", "See [the plan](#next-steps).\n\n# Intro\n\n## Next steps\n\nDo it.‸", async () => {
    await cmdClick('[data-href="#next-steps"]');
  }, "See [the plan](#next-steps).\n\n# Intro\n\n## ‸Next steps\n\nDo it.");
  // Text after the heading too, so the view can take it to the top.
  const far = "See [it](#far).\n\n" + "p\n\n".repeat(60) + "# Far\n\n" + "q\n\n".repeat(60) + "End";
  await test("cmd-clicking a #link scrolls its heading near the top", far + "‸", async () => {
    await evaluate("document.querySelector('.editor').parentElement.scrollTop = 0");
    await cmdClick('[data-href="#far"]');
    await sleep(50);
    const top = await evaluate(`(() => {
      const h = [...document.querySelectorAll('.editor .b')].find(b => b.textContent.includes('Far'));
      return h.getBoundingClientRect().top - document.querySelector('.editor').parentElement.getBoundingClientRect().top;
    })()`);
    if (!(top >= 0 && top <= 48)) throw new Error(`heading at ${top}px from the top`);
  }, far.replace("# Far", "# ‸Far"));
  await test("a #link to no heading goes nowhere", "See [x](#nowhere).\n\nEnd‸", async () => {
    await cmdClick('[data-href="#nowhere"]');
  }, "See [x](#nowhere).\n\nEnd‸");
  await test("cmd-clicking a web link outside the app opens it in a tab", "See [x](https://x.org/a).‸", async () => {
    await evaluate("window.open = (url, target) => { window.__tab = [url, target]; }");
    await cmdClick('[data-href="https://x.org/a"]');
    await sleep(50);
    const tab = await evaluate("JSON.stringify(window.__tab)");
    if (tab !== JSON.stringify(["https://x.org/a", "_blank"])) throw new Error(`opened ${tab}`);
  }, "See [x](https://x.org/a).‸");
  await test("a spelling correction replaces its word", "The reprot is ready.|", async () => {
    await evaluate(`(() => {
      const ed = document.querySelector(".editor");
      const walker = document.createTreeWalker(ed, NodeFilter.SHOW_TEXT);
      let node;
      while ((node = walker.nextNode()) && !node.data.includes("reprot")) {}
      const start = node.data.indexOf("reprot");
      const range = new StaticRange({ startContainer: node, startOffset: start, endContainer: node, endOffset: start + 6 });
      ed.dispatchEvent(new InputEvent("beforeinput", { inputType: "insertReplacementText", data: "report", targetRanges: [range], bubbles: true, cancelable: true }));
    })()`);
  }, "The report| is ready.");
  await test("the system's Font menu sets superscripts, and can't underline", "a |b| c", async () => {
    const format = (inputType) => evaluate(`document.querySelector(".editor").dispatchEvent(new InputEvent("beforeinput", { inputType: "${inputType}", bubbles: true, cancelable: true }))`);
    await format("formatUnderline");
    await format("formatSuperscript");
  }, "a ^|b|^ c");
  await test("the system's Font menu sets subscripts", "H|2|O", async () => {
    await evaluate(`document.querySelector(".editor").dispatchEvent(new InputEvent("beforeinput", { inputType: "formatSubscript", bubbles: true, cancelable: true }))`);
  }, "H~|2|~O");
  await test("brackets are typed in pairs", "See |", async () => {
    await type("[docs](u");
    await key("Backspace");
    await key("Backspace");
    await type("(x");
  }, "See [docs](x|)");
  await test("option-arrows move list items", "- a\n- b\n- c|", async () => {
    await key("ArrowUp", { alt: true });
    await key("ArrowUp", { alt: true });
    await key("ArrowDown", { alt: true });
  }, "- a\n- c|\n- b");
  await test("cmd-option-arrows move sections", "# A\n\na\n\n# B\n\nb|\n\n# C\n\nc", async () => {
    await key("ArrowUp", { cmd: true, alt: true });
    await key("ArrowDown", { cmd: true, alt: true });
    await key("ArrowDown", { cmd: true, alt: true });
  }, "# A\n\na\n\n# C\n\nc\n\n# B\n\nb|");
  {
    await load("See $x^2$ here.\n\nEnd");
    await sleep(100);
    const flagged = await evaluate("document.querySelectorAll('.math-error').length");
    const ok = flagged === 0;
    results.push(ok);
    console.log(ok ? "  ok  outside the app, formulas show as source, not as errors" : `FAIL  math flagged without a backend (${flagged})`);
  }
  await test("types across highlighted code", "@code(js)\nlet a| = \"s\";\n@end(code)", async () => {
    await type("b");
    for (let i = 0; i < 3; i++) await key("ArrowRight");
    await type("t");
    for (let i = 0; i < 2; i++) await key("ArrowRight");
    await type("!");
    if ((await evaluate("document.querySelectorAll('.tk-kw, .tk-str').length")) !== 2) throw new Error("not highlighted");
  }, "@code(js)\nlet ab = t\"s!|\";\n@end(code)");

  const expectEq = async (expr, want) => {
    const got = await evaluate(expr);
    if (got !== want) throw new Error(`${expr} = ${JSON.stringify(got)}, expected ${JSON.stringify(want)}`);
  };

  await test("typed sub- and superscripts render once the caret leaves", "Water is |", async () => {
    await type("H~2~O, m^2^ ");
    await expectEq("[...document.querySelectorAll('.editor sub, .editor sup')].map(e => e.tagName + ':' + e.innerText).join()", "SUB:2,SUP:2");
    await expectEq("document.querySelector('.editor sub .mk').getClientRects().length", 0);
  }, "Water is H~2~O, m^2^ |");

  console.log("references");
  await test("renaming a heading marks the links it loses", "See [the plan](#plan).\n\n# Plan‸", async () => {
    await expectEq("document.querySelectorAll('.link.missing').length", 0);
    await type("s");
    await expectEq("document.querySelector('.link.missing')?.title",
      "no heading is labeled or titled `#plan`; link to a heading's label, or to its title written as the outline shows it");
    await key("Backspace");
    await expectEq("document.querySelectorAll('.link.missing').length", 0);
  }, "See [the plan](#plan).\n\n# Plan‸");
  await test("a reference reads as its target away from the caret", "---\nnumbering: true\n---\n# A {#sec-a}\n\nSee @ref(sec-a) and @ref(nope).|", async () => {
    await expectEq("getComputedStyle(document.querySelector('.ref[data-ref]'), '::before').content", '"Section 1"');
    await expectEq("document.querySelector('.ref[data-ref] .mk').getClientRects().length", 0);
    await expectEq("document.querySelector('.ref.missing').textContent", "@ref(nope)");
  }, "---\nnumbering: true\n---\n# A {#sec-a}\n\nSee @ref(sec-a) and @ref(nope).|");
  await test("a citation reads as its number, and @references() lists what is cited", "@source(k, type=book, title=\"T\")\n\nSee @cite(k).\n\n@references()\n\nend|", async () => {
    await expectEq("getComputedStyle(document.querySelector('.cite[data-ref]'), '::before').content", '"[1]"');
    await expectEq("document.querySelector('.biblio .entry')?.textContent", "[1] T.");
  }, "@source(k, type=book, title=\"T\")\n\nSee @cite(k).\n\n@references()\n\nend|");
  await test("a reference shows its label at the caret", "# A {#sec-a}\n\nSee @ref(sec-a|).", async () => {
    await expectEq("getComputedStyle(document.querySelector('.ref[data-ref]'), '::before').content", "none");
    await expectEq("document.querySelector('.ref[data-ref] .mk').getClientRects().length", 1);
  }, "# A {#sec-a}\n\nSee @ref(sec-a|).");

  await test("blocks are numbered like the PDF", "---\nnumbering: true\n---\n# A\n\n## B\n\n@table(caption=\"Speed\")\n@header(a)\n@end(table)\n\n@math() {#e}\nx\n@end(math)\n\nend‸", async () => {
    const before = (sel) => `getComputedStyle(document.querySelector(${JSON.stringify(sel)}), '::before').content`;
    await expectEq(before(".h2"), '"1.1"');
    await expectEq("document.querySelector('.caption').textContent", "Table 1: Speed");
    await expectEq("getComputedStyle(document.querySelector('.mathblock'), '::after').content", '"(1)"');
  }, "---\nnumbering: true\n---\n# A\n\n## B\n\n@table(caption=\"Speed\")\n@header(a)\n@end(table)\n\n@math() {#e}\nx\n@end(math)\n\nend‸");

  const refDoc = "---\nnumbering: true\n---\n# Intro {#sec-intro}\n\n@table(caption=\"Speed\") {#tbl-speed}\n@header(a)\n@end(table)\n\n@math() {#eq-t}\nx\n@end(math)\n\nSee ";
  await test("typing @ref( suggests labels, Enter takes one", refDoc + "‸", async () => {
    await type("@ref(t");
    // Just below the caret, even though the table above was re-laid out, once
    // a frame is drawn: those just after the browser starts come late.
    const below = "document.querySelector('.completion')?.getBoundingClientRect().top - getSelection().getRangeAt(0).getBoundingClientRect().bottom";
    let gap;
    let near = false;
    for (let i = 0; i < 50 && !near; i++) {
      if (i > 0) await sleep(20);
      gap = await evaluate(below);
      // Nothing is near while the popup isn't there.
      near = Math.abs(gap - 4) <= 1;
    }
    if (!near) throw new Error(`popup is ${gap}px below the caret`);
    await expectEq(
      "[...document.querySelectorAll('.completion li')].map(li => [...li.children].map(c => c.textContent).join(' ')).join(' / ')",
      "tbl-speed Table 1 / sec-intro Section 1 / eq-t Equation 1",
    );
    await key("Enter");
    await sleep(30);
    await expectEq("document.querySelectorAll('.completion').length", 0);
  }, refDoc + "@ref(tbl-speed‸)");
  const citeDoc = "@source(knuth, type=book, title=\"The TeXbook\")\n@source(lamport, type=book, title=\"LaTeX\")\n\nSee ";
  await test("typing @cite( suggests sources, Enter takes one", citeDoc + "‸", async () => {
    await type("@cite(k");
    await sleep(80);
    await expectEq(
      "[...document.querySelectorAll('.completion li')].map(li => [...li.children].map(c => c.textContent).join(' ')).join(' / ')",
      "knuth The TeXbook",
    );
    await key("Enter");
  }, citeDoc + "@cite(knuth‸)");
  await test("typing @ci offers @cite; taking it opens the sources", citeDoc + "‸", async () => {
    await type("@ci");
    await sleep(80);
    await expectEq("document.querySelector('.completion li .completion-label')?.textContent", "@cite");
    await key("Enter");
    await sleep(80);
    await expectEq(
      "[...document.querySelectorAll('.completion li')].map(li => [...li.children].map(c => c.textContent).join(' ')).join(' / ')",
      "knuth The TeXbook / lamport LaTeX",
    );
    await key("Enter");
  }, citeDoc + "@cite(knuth‸)");
  await test("arrows pick a suggestion, Escape closes", refDoc + "‸", async () => {
    await type("@ref(");
    await key("ArrowDown");
    await sleep(50);
    // The editor points a screen reader at the picked suggestion, and stops
    // once the list closes.
    const pointed = "(e => [e.getAttribute('aria-controls'), document.getElementById(e.getAttribute('aria-activedescendant'))?.firstElementChild?.textContent].join(','))(document.querySelector('.editor'))";
    await expectEq(pointed, "completion-list,tbl-speed");
    await key("Escape");
    await expectEq("document.querySelectorAll('.completion').length", 0);
    await expectEq(pointed, ",");
    await type("e");
    await key("Tab");
  }, refDoc + "@ref(eq-t‸)");
  const manyDoc = Array.from({ length: 20 }, (_, i) => `# Part ${i} {#sec-${i}}`).join("\n\n") + "\n\nSee ";
  await test("arrows keep the picked suggestion in a long list on screen", manyDoc + "‸", async () => {
    await type("@ref(");
    await sleep(80);
    const onScreen = async () => {
      const [list, item] = await evaluate(`["ul.completion", "li.selected"].map(s => { const r = document.querySelector(s).getBoundingClientRect(); return [r.top, r.bottom]; })`);
      if (item[0] < list[0] || item[1] > list[1]) throw new Error(`picked item at ${item}, list at ${list}`);
    };
    const n = await evaluate("document.querySelectorAll('.completion li').length");
    const shown = await evaluate("(l => l.scrollHeight > l.clientHeight)(document.querySelector('.completion'))");
    if (!shown) throw new Error(`all ${n} suggestions fit: the list can't scroll`);
    // The arrows move the pick within the list rather than build a new one.
    await evaluate("window.__list = document.querySelector('.completion')");
    // Down past the bottom edge, then on round to the first again.
    for (let i = 0; i < n - 1; i++) await key("ArrowDown");
    await sleep(50);
    await expectEq("document.querySelector('li.selected').id", `completion-item-${n - 1}`);
    await onScreen();
    await key("ArrowDown");
    await sleep(50);
    await expectEq("document.querySelector('li.selected').id", "completion-item-0");
    await onScreen();
    await expectEq("document.querySelector('.completion') === window.__list", true);
    await key("Escape");
  }, manyDoc + "@ref(‸)");

  const longLabel = "x".repeat(80);
  const longDoc = `# Long {#${longLabel}}\n\n`;
  await test("a suggestion's name stays in sight beside a long description", longDoc + "‸", async () => {
    // Whether the name is cut short, and whether anything sticks out of the list.
    const fit = `(() => {
      const list = document.querySelector(".completion");
      const label = list.querySelector(".completion-label");
      return [label.textContent, label.scrollWidth > label.clientWidth, list.scrollWidth > list.clientWidth].join(" ");
    })()`;
    await type("@tabl");
    await sleep(80);
    await expectEq(fit, "@table false false");
    await key("Escape");
    // A name too long for the list is cut short itself.
    for (let i = 0; i < 4; i++) await key("Backspace");
    await type("ref(x");
    await sleep(80);
    await expectEq(fit, `${longLabel} true false`);
    await key("Escape");
  }, longDoc + "@ref(x‸)");

  const linkDoc = "# Intro {#sec-intro}\n\n## Next steps\n\n## Costs\n\nSee ";
  await test("typing a #link suggests headings, Enter takes one", linkDoc + "‸", async () => {
    await type("[the plan](#ne");
    await sleep(80);
    await expectEq(
      "[...document.querySelectorAll('.completion li')].map(li => [...li.children].map(c => c.textContent).join(' ')).join(' / ')",
      "next-steps Next steps",
    );
    await key("Enter");
    await sleep(30);
    await expectEq("document.querySelectorAll('.completion').length", 0);
  }, linkDoc + "[the plan](#next-steps‸)");

  await test("@code( suggests languages; one taken lets Enter start the code", "Code:\n\n‸", async () => {
    await type("@code(merm");
    await sleep(30);
    await expectEq("document.querySelector('.completion li')?.textContent", "mermaidMermaid");
    await key("Enter");
    await key("Enter");
    await type("@code(py");
    await sleep(30);
    await expectEq("document.querySelectorAll('.completion').length", 0);
  }, "Code:\n\n@code(mermaid)\n@code(py‸)\n@end(code)");

  await test("a language taken in a closed code block, Enter goes on in its code", "@code(ru‸)\nx\n@end(code)", async () => {
    await type("s");
    await sleep(30);
    await expectEq("document.querySelector('.completion li')?.textContent", "rustRust");
    await key("Enter");
    await key("Enter");
    await type("y");
  }, "@code(rust)\ny‸\nx\n@end(code)");

  await test("typing :shortcode suggests emoji, Enter takes one", "Done ‸", async () => {
    await type(":tad");
    await sleep(80);
    await expectEq("document.querySelector('.completion li')?.textContent", "🎉:tada:");
    await key("Enter");
    await sleep(30);
    await expectEq("document.querySelectorAll('.completion').length", 0);
    await type(" At 10:30");
    await sleep(30);
    await expectEq("document.querySelectorAll('.completion').length", 0);
  }, "Done 🎉 At 10:30‸");

  console.log("outline");
  await test("the outline lists sections and jumps to them", "# A\n\ntext\n\n## B\n\nmore|", async () => {
    await key("o", { cmd: true, shift: true });
    await sleep(50);
    await expectEq("[...document.querySelectorAll('.outline-item')].map(b => b.textContent).join(' / ')", "A / B");
    await expectEq("document.querySelector('.outline-item.current[aria-current=location]')?.textContent", "B");
    await evaluate("document.querySelector('.outline-item').click()");
    await sleep(30);
    await expectEq("document.querySelector('.outline-item.current[aria-current=location]')?.textContent", "A");
    await type("X");
    await key("o", { cmd: true, shift: true });
    await sleep(30);
    await expectEq("document.querySelectorAll('.outline').length", 0);
  }, "# X|A\n\ntext\n\n## B\n\nmore");

  await test("the outline keeps the caret's section in sight", "# H0\n\ntext\n\n# H1\n\ntext\n\n# H2\n\ntext\n\n# H3\n\ntext\n\n# H4\n\ntext\n\n# H5\n\ntext\n\n# H6\n\ntext\n\n# H7\n\ntext\n\n# H8\n\ntext\n\n# H9\n\ntext\n\n# H10\n\ntext\n\n# H11\n\ntext\n\n# H12\n\ntext\n\n# H13\n\ntext\n\n# H14\n\ntext\n\n# H15\n\ntext\n\n# H16\n\ntext\n\n# H17\n\ntext\n\n# H18\n\ntext\n\n# H19\n\ntext\n\n# H20\n\ntext\n\n# H21\n\ntext\n\n# H22\n\ntext\n\n# H23\n\ntext\n\n# H24\n\ntext\n\n# H25\n\ntext\n\n# H26\n\ntext\n\n# H27\n\ntext\n\n# H28\n\ntext\n\n# H29\n\ntext\n\n# H30\n\ntext\n\n# H31\n\ntext\n\n# H32\n\ntext\n\n# H33\n\ntext\n\n# H34\n\ntext\n\n# H35\n\ntext\n\n# H36\n\ntext\n\n# H37\n\ntext\n\n# H38\n\ntext\n\n# H39\n\ntext\n\n# H40\n\ntext\n\n# H41\n\ntext\n\n# H42\n\ntext\n\n# H43\n\ntext\n\n# H44\n\ntext\n\n# H45\n\ntext\n\n# H46\n\ntext\n\n# H47\n\ntext\n\n# H48\n\ntext\n\n# H49\n\ntext\n\n# H50\n\ntext\n\n# H51\n\ntext\n\n# H52\n\ntext\n\n# H53\n\ntext\n\n# H54\n\ntext\n\n# H55\n\ntext\n\n# H56\n\ntext\n\n# H57\n\ntext\n\n# H58\n\ntext\n\n# H59\n\ntext|", async () => {
    await key("o", { cmd: true, shift: true });
    await sleep(100);
    // The current entry's text, and whether it is in the outline's sight.
    const current = `(() => {
      const nav = document.querySelector("nav.outline:not(.files)").getBoundingClientRect();
      const el = document.querySelector("nav.outline .current"), at = el.getBoundingClientRect();
      return el.textContent + ":" + (at.top >= nav.top && at.bottom <= nav.bottom);
    })()`;
    await expectEq(current, "H59:true");
    await key("ArrowUp", { cmd: true, commands: ["MoveToBeginningOfDocument"] });
    await sleep(100);
    await expectEq(current, "H0:true");
    await key("o", { cmd: true, shift: true });
  }, "# |H0\n\ntext\n\n# H1\n\ntext\n\n# H2\n\ntext\n\n# H3\n\ntext\n\n# H4\n\ntext\n\n# H5\n\ntext\n\n# H6\n\ntext\n\n# H7\n\ntext\n\n# H8\n\ntext\n\n# H9\n\ntext\n\n# H10\n\ntext\n\n# H11\n\ntext\n\n# H12\n\ntext\n\n# H13\n\ntext\n\n# H14\n\ntext\n\n# H15\n\ntext\n\n# H16\n\ntext\n\n# H17\n\ntext\n\n# H18\n\ntext\n\n# H19\n\ntext\n\n# H20\n\ntext\n\n# H21\n\ntext\n\n# H22\n\ntext\n\n# H23\n\ntext\n\n# H24\n\ntext\n\n# H25\n\ntext\n\n# H26\n\ntext\n\n# H27\n\ntext\n\n# H28\n\ntext\n\n# H29\n\ntext\n\n# H30\n\ntext\n\n# H31\n\ntext\n\n# H32\n\ntext\n\n# H33\n\ntext\n\n# H34\n\ntext\n\n# H35\n\ntext\n\n# H36\n\ntext\n\n# H37\n\ntext\n\n# H38\n\ntext\n\n# H39\n\ntext\n\n# H40\n\ntext\n\n# H41\n\ntext\n\n# H42\n\ntext\n\n# H43\n\ntext\n\n# H44\n\ntext\n\n# H45\n\ntext\n\n# H46\n\ntext\n\n# H47\n\ntext\n\n# H48\n\ntext\n\n# H49\n\ntext\n\n# H50\n\ntext\n\n# H51\n\ntext\n\n# H52\n\ntext\n\n# H53\n\ntext\n\n# H54\n\ntext\n\n# H55\n\ntext\n\n# H56\n\ntext\n\n# H57\n\ntext\n\n# H58\n\ntext\n\n# H59\n\ntext");
  await test("the outline moves between headings from the keyboard", "# A\n\n## B\n\n# C\n\nend|", async () => {
    await key("o", { cmd: true, shift: true });
    await sleep(50);
    // Tab's one stop in it is the section the caret is in.
    await expectEq("[...document.querySelectorAll('.outline-item')].map(b => b.tabIndex).join()", "-1,-1,0");
    await evaluate("document.querySelector('.outline-item').focus()");
    const at = "document.activeElement.textContent + ':' + getComputedStyle(document.activeElement).outlineStyle";
    await key("ArrowDown");
    await expectEq(at, "B:solid");
    await key("End");
    await expectEq(at, "C:solid");
    await key("ArrowUp");
    await key("Home");
    await expectEq(at, "A:solid");
    await key("Enter");
    await sleep(30);
    await expectEq("document.querySelector('.outline-item.current')?.textContent", "A");
    await key("o", { cmd: true, shift: true });
  }, "# |A\n\n## B\n\n# C\n\nend");

  await test("counts the selected words", "one |two three four", async () => {
    for (let i = 0; i < 7; i++) await key("ArrowRight", { shift: true });
    await sleep(30);
    await expectEq("document.querySelector('.status-count').textContent", "2 of 4 words · 18 characters");
    await key("ArrowRight");
    await sleep(30);
    await expectEq("document.querySelector('.status-count').textContent", "4 words · 18 characters");
  }, "one two thr|ee four");

  await test("counts the words a reader sees, not the markup", "|# Plan\n\n- **Ship** it\n\n\\newpage", async () => {
    await sleep(30);
    await expectEq("document.querySelector('.status-count').textContent", "3 words · 11 characters");
  }, "|# Plan\n\n- **Ship** it\n\n\\newpage");

  await test("counts each Chinese character as a word, and dashes as none", "|我爱你 — ok", async () => {
    await sleep(30);
    await expectEq("document.querySelector('.status-count').textContent", "4 words · 8 characters");
  }, "|我爱你 — ok");

  await test("a footnote reads as its number, its text on hover", "See[^n].\n\n[^n]: Old.|", async () => {
    const ref = "(() => { const r = document.querySelector('.i.fnref'); return [getComputedStyle(r, '::before').content, r.title].join(); })()";
    await expectEq(ref, '"1",Old.');
    // Editing the note updates what the reference shows.
    await type("x");
    await sleep(30);
    await expectEq(ref, '"1",Old.x');
  }, "See[^n].\n\n[^n]: Old.x|");

  await test("a definition list shows its terms in bold, the : only where the caret is", "API\n: Interface.\n\n|", async () => {
    const look = "(() => { const t = getComputedStyle(document.querySelector('.b.dl > .nb.p')).fontWeight; const m = getComputedStyle(document.querySelector('.dm')).color; return t + ',' + (m === 'rgba(0, 0, 0, 0)' ? 'hidden' : 'shown'); })()";
    await expectEq(look, "700,hidden");
    await key("ArrowUp");
    await key("ArrowUp");
    await sleep(30);
    await expectEq(look, "700,shown");
  }, "API\n|: Interface.\n\n");

  await test("Enter after a definition starts another, and twice ends them", "API\n: Interface.|", async () => {
    await key("Enter");
    await type("Also a word.");
    await key("Enter");
    await key("Enter");
    await type("SLA");
  }, "API\n: Interface.\n: Also a word.\nSLA|");

  await test("a footnote with no note is marked, until it has one", "See[^n].\n\n|", async () => {
    const title = "document.querySelector('.i.fnref')?.title";
    await expectEq(title, "there is no footnote `[^n]`; write it on a line of its own: `[^n]: …`");
    await type("[^n]: Here.");
    await sleep(30);
    await expectEq(title, "Here.");
  }, "See[^n].\n\n[^n]: Here.|");

  await test("counts errors and warnings, and steps through them", "See $(x$ and $@(y)$.|", async () => {
    await sleep(30);
    const problems = "document.querySelector('.status-problems')?.textContent ?? 'none'";
    await expectEq(problems, "1 error · 1 warning");
    await evaluate("document.querySelector('.status-problems').click()");
    await sleep(30);
    await expectEq("document.querySelector('.status-msg').textContent", "Line 1: unclosed `(`");
    await evaluate("document.querySelector('.status-problems').click()");
    await sleep(30);
    await expectEq("document.querySelector('.status-msg').textContent", "Line 1: `@(…)` changes nothing here; write `y`");
    await load("Fine $x$.");
    await sleep(30);
    await expectEq(problems, "none");
    await load("See $(x$ and $@(y)$.");
    await sleep(30);
    await evaluate("document.querySelector('.status-problems').click()");
    await sleep(30);
  }, "See $|(|x$ and $@(y)$.");

  await test("counts one word as one", "|a", async () => {
    await sleep(30);
    await expectEq("document.querySelector('.status-count').textContent", "1 word · 1 character");
  }, "|a");

  console.log("nesting");
  {
    // As deep as Rin allows (rinc::MAX_NESTING), and deeper: the editor,
    // in WebAssembly's 1 MiB stack, keeps working and reports the errors.
    const MAX = 32;
    const turn = (n, kinds) => [
      Array.from({ length: n }, (_, k) => kinds[k % kinds.length][0]).join(""),
      Array.from({ length: n }, (_, k) => kinds[(n - 1 - k) % kinds.length][1]).join(""),
    ];
    // Callouts: the only blocks that nest.
    const blocks = (n, c) => "@callout(note)\n".repeat(n) + c + "\n" + "@end(callout)\n".repeat(n);
    const styles = (n, c) => {
      const [open, close] = turn(n, [["{red}", "{/}"], ["*", "*"], ["~~", "~~"], ["==", "=="]]);
      return open + c + close;
    };
    const formula = (n) => {
      const [open, close] = turn(n, [["@(", ")"], ["(", ")"], ["", "!"], ["@sqrt(", ")"]]);
      return open + "x" + close;
    };
    const values = (n) => "[".repeat(n) + "x" + "]".repeat(n);
    const problems = "document.querySelector('.status-problems')?.textContent ?? 'none'";
    // Types, then checks that one problem is that the document nests too
    // deep, or that there is no error. A debug build takes a while over
    // such documents, so the count is waited for. Stepping through the
    // problems moves the caret, so it is put back after.
    const typed = async (tooDeep) => {
      await type("y");
      await sleep(500);
      let shown = await evaluate(problems);
      for (let i = 0; i < 30 && shown.includes("error") !== tooDeep; i++) {
        await sleep(100);
        shown = await evaluate(problems);
      }
      if (shown.includes("error") !== tooDeep) throw new Error(`problems: ${shown}`);
      if (!tooDeep) return;
      const count = shown.match(/\d+/g).reduce((a, b) => a + Number(b), 0);
      const messages = [];
      for (let i = 0; i < count; i++) {
        await evaluate("document.querySelector('.status-problems').click()");
        await sleep(30);
        messages.push(await evaluate("document.querySelector('.status-msg').textContent"));
      }
      const end = await evaluate("new TextEncoder().encode(wasmBindings.rinee_text()).length");
      await evaluate(`wasmBindings.rinee_select(${end}, ${end})`);
      if (!messages.some((m) => m.includes(`at most ${MAX} deep`))) throw new Error(`problems: ${messages}`);
    };

    const chain = Array.from({ length: 1000 }, (_, k) => `[^n${k}]: Note ${k}[^n${k + 1}].\n`).join("") + "[^n1000]: The last.\n";
    const deepest =
      `@source(deep, type=book, title=@format(${styles(MAX, "Title")}), year=2020)\n\n` +
      blocks(MAX, styles(MAX, `$${formula(MAX)}$ @cite(deep)[^n0]`)) +
      `\n\n@math()\n${formula(MAX)}\n@end(math)\n\n@references()\n\n${chain}`;
    await test("a document nested as deep as Rin allows has no errors", deepest + "‸", () => typed(false), deepest + "y‸");

    for (const n of [MAX + 1, 10000]) {
      const docs = {
        blocks: blocks(n, "x"),
        styles: styles(n, "x"),
        "inline formulas": `$${formula(n)}$`,
        "display formulas": `@math()\n${formula(n)}\n@end(math)`,
        "source fields": `@source(a, type=book, title="A", note=${values(n)})\n\n@references()\n\nx @cite(a)`,
        citations: `@source(a, type=book, title="A")\n\n@references()\n\nx @cite(a, page=${values(n)})`,
        "every kind at once": blocks(n, styles(n, `$${formula(n)}$`)),
      };
      for (const [what, doc] of Object.entries(docs)) {
        await test(`${what} nested ${n} deep are an error`, doc + "‸", () => typed(true), doc + "y‸");
      }
    }
  }

  console.log("zoom");
  await test("zooms the text in and back", "Text|", async () => {
    const size = "getComputedStyle(document.querySelector('.editor')).fontSize";
    await key("=", { cmd: true });
    await key("=", { cmd: true });
    await expectEq(size, "21.25px");
    await expectEq("localStorage.getItem('rinee.zoom')", "1.25");
    await key("0", { cmd: true, shift: true });
    await expectEq(size, "17px");
  }, "Text|");

  console.log("find and replace");
  const waitFor = async (expr) => {
    for (let i = 0; i < 50 && !(await evaluate(expr)); i++) await sleep(20);
  };
  const find = async (query) => {
    await key("f", { cmd: true });
    await waitFor("document.activeElement?.placeholder === 'Find'");
    await type(query);
  };
  await test("find selects the match after the caret", "a cat |and a Cat", async () => {
    await find("cat");
    await expectEq("document.querySelector('.find-count').textContent", "2 of 2");
    await expectEq("CSS.highlights.get('find').size + CSS.highlights.get('find-current').size", 2);
    await key("Escape");
  }, "a cat and a |Cat|");
  await test("enter finds the next match, wrapping", "a cat |and a cat", async () => {
    await find("cat");
    await key("Enter");
    await key("Escape");
  }, "a |cat| and a cat");
  await test("closing returns to the editor", "x cat|", async () => {
    await find("cat");
    await key("Escape");
    await key("ArrowRight");
    await type("s");
  }, "x cats|");
  await test("match case", "Cat cat|", async () => {
    await find("cat");
    const pressed = "document.querySelector('.find-opt[aria-label=\"Match case\"]').getAttribute('aria-pressed')";
    await expectEq(pressed, "false");
    await evaluate("document.querySelector('.find-opt[title=\"Match case\"]').click()");
    await expectEq("document.querySelector('.find-count').textContent", "1 of 1");
    // A screen reader hears the toggle's state, the count, and what the
    // arrow buttons do.
    await expectEq(pressed, "true");
    await expectEq("document.querySelector('.find-count').getAttribute('aria-live')", "polite");
    await expectEq("[...document.querySelectorAll('.findbar [aria-label]')].map(e => e.getAttribute('aria-label')).join(',')",
      "Find,Match case,Whole word,Regular expression,Previous match,Next match,Close Find,Replace with,Replace all");
    await key("Escape");
  }, "Cat |cat|");
  await test("replace one, then the next is selected", "|a cat and a cat", async () => {
    await find("cat");
    await key("f", { cmd: true, alt: true });
    await waitFor("document.activeElement?.placeholder === 'Replace'");
    await type("dog");
    await key("Enter");
    await key("Escape");
  }, "a dog and a |cat|");
  const regex = "document.querySelector('.find-opt[title^=\"Regular expression\"]').click()";
  await test("regular expressions replace with their groups", "|See Fig. 3 and Fig. 12.", async () => {
    await find("Fig\\. (\\d+)");
    await evaluate(regex);
    await expectEq("document.querySelector('.find-count').textContent", "1 of 2");
    await key("f", { cmd: true, alt: true });
    await waitFor("document.activeElement?.placeholder === 'Replace'");
    await type("@ref(fig-$1)");
    await key("Enter");
    await key("Enter", { cmd: true });
    await expectEq("wasmBindings.rinee_text()", "See @ref(fig-3) and @ref(fig-12).");
    await evaluate(regex);
    await key("Escape");
  }, "See @ref(fig-3) and @ref(fig-12)|.");
  await test("a bad pattern says why", "a(b|", async () => {
    await find("(");
    await evaluate(regex);
    await expectEq("document.querySelector('.find-count').textContent", "found open group without closing ')'");
    await evaluate(regex);
    await expectEq("document.querySelector('.find-count').textContent", "1 of 1");
    await key("Escape");
  }, "a|(|b");
  await test("replace all is one undo step", "|a cat and a cat", async () => {
    await find("cat");
    await key("f", { cmd: true, alt: true });
    await waitFor("document.activeElement?.placeholder === 'Replace'");
    await type("dog");
    await key("Enter", { cmd: true });
    await expectEq("wasmBindings.rinee_text()", "a dog and a dog");
    await key("Escape");
    await key("z", { cmd: true });
  }, "a |cat| and a cat");

  console.log("images (paste in a browser)");
  const pasteImage = (name) => evaluate(`(() => {
    const dt = new DataTransfer();
    dt.items.add(new File([new Uint8Array([137, 80, 78, 71])], ${JSON.stringify(name)}, { type: "image/png" }));
    document.querySelector(".editor").dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
  })()`);
  await test("pasting an image outside the app changes nothing", "a |b| c", async () => {
    await pasteImage("image.png");
    await sleep(50);
    await expectEq("document.querySelector('.status-msg').textContent", "Images can be added in the rinee app");
  }, "a |b| c");

  // The rest runs against a stand-in for the Tauri backend. Session
  // storage presets what a test needs: a recovery copy, a dialog answer.
  // A message box takes the focus, as the native one does.
  await send("Page.addScriptToEvaluateOnNewDocument", { source: `
    window.__calls = [];
    window.__args = {};
    window.__listeners = {};
    const preset = (k, d) => JSON.parse(sessionStorage.getItem(k) ?? JSON.stringify(d));
    // An export request's envelope (rinee_core::export), for tests to read.
    const envelope = (b) => {
      const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
      let at = 0;
      const u64 = () => { const n = Number(v.getBigUint64(at, true)); at += 8; return n; };
      const str = () => { const n = v.getUint32(at, true); const s = new TextDecoder().decode(b.subarray(at + 4, at + 4 + n)); at += 4 + n; return s; };
      const opt = () => b[at++] ? str() : null;
      const session = u64(), revision = u64(), context = u64(), docPath = opt();
      const target = b[at++] ? "title" : "outPath";
      return { session, revision, context, docPath, [target]: str(), frame: b.length - at };
    };
    const exported = (r, warnings) => ({ session: r.session, revision: r.revision, context: r.context, warnings });
    window.__TAURI__ = {
      core: { invoke: async (cmd, args) => {
        __calls.push(cmd);
        __args[cmd] = cmd === "export_pdf" || cmd === "print_pdf" ? envelope(args) : args;
        if (cmd === "save_image" && window.__saveImage) return window.__saveImage(args);
        if (cmd === "save_image") return "assets/" + args.name;
        if (cmd === "import_image") return { path: args.path.split("/").pop(), copied: false };
        if (cmd === "take_recovery") return preset("recovery", null);
        if (cmd === "custom_css") return preset("css", "");
        if (cmd === "update_state") return preset("update", null);
        if (cmd === "show_document") return preset("shown", false);
        if (cmd === "read_file") return { path: args.path, text: preset("disk", ""), modified: preset("modified", 1) };
        if (cmd === "file_modified") return preset("modified", 1);
        if (cmd === "write_file") {
          if (args.expectedModified != null && preset("conflict", false)) throw "rinee:changed-on-disk";
          if (preset("writeError", false)) throw "disk full";
          return 2;
        }
        if (cmd === "export_pdf") return exported(__args[cmd], []);
        // The request's frame holds the formula's source as it is.
        if (cmd === "render_math") return new TextDecoder().decode(args).includes("drawn") ? '<svg class="drawn"></svg>' : null;
        if (cmd === "open_data") return 1;
        // Holds what a test says the files are now, as they are read; those
        // of the same document and generation are kept, at their version.
        if (cmd === "read_data_files") {
          const v = new DataView(args.buffer, args.byteOffset, args.byteLength);
          const n = (at) => Number(v.getBigUint64(at, true));
          const [number, generation, context] = [n(8), n(16), n(24)];
          const str = () => { const len = v.getUint32(at, true); at += 4 + len; return new TextDecoder().decode(args.subarray(at - len, at)); };
          let at = 33;
          if (args[32]) str();
          const paths = [];
          while (at < args.length) paths.push(str());
          const now = { number, data: window.__chartData ?? 1, broken: window.__chartBroken, huge: window.__chartHuge };
          await window.__readHeld;
          if (window.__readFails) throw "the disk is gone";
          const same = window.__held?.generation === generation && __held.context === context;
          const files = Object.fromEntries(paths.map((p) => [p, (same && __held.files[p]) || now]));
          window.__held = { generation, context, files };
          (window.__reads ??= []).push(paths);
          return paths.map((p) => files[p].number);
        }
        // A request to draw ends in its source; errors are at places in it.
        if (cmd === "render_chart") {
          const text = new TextDecoder().decode(args);
          const version = Number(new DataView(args.buffer, args.byteOffset, args.byteLength).getBigUint64(8, true));
          const source = text.slice(text.search(/@(chart|plot|table)\\(/));
          // A test can hold a plot's drawing, as long sampling would.
          if (source.startsWith("@plot(")) await window.__plotHeld;
          // Or a chart's, by its caption.
          if (window.__chartHeld && source.includes(__chartHeld.caption)) await __chartHeld.until;
          const file = source.startsWith("@plot(") ? { data: 1 } : __held.files[source.match(/"(.*?)"/)[1]];
          if (file.number !== undefined && file.number !== version) return null;
          // A plot whose g has no real value, as sampling would find.
          const g = source.indexOf("g(x) = @sqrt(-1");
          if (source.startsWith("@plot(") && g >= 0) {
            const warnings = [{ start: g, end: g + 1, message: "no sampled x between -1 and 1 gives \\u0060g\\u0060 a real value", help: null }];
            return { html: '<svg class="chart-drawn" viewBox="0 0 100 60" width="50%"></svg>', errors: [], warnings };
          }
          if (file.broken) return { html: null, errors: [{ start: 0, end: 6, message: "s.csv has no column v", help: null }] };
          const at = source.indexOf('"missing.csv"');
          if (at >= 0) return { html: null, errors: [{ start: at, end: at + 13, message: "can't read the file \\u0060missing.csv\\u0060", help: null }] };
          // A test can give the file's rows, the first its names, of which
          // the source may pick.
          if (source.startsWith("@table(") && window.__rows) {
            const __rows = window.__rowsOf?.[source.match(/"(.*?)"/)[1]] ?? window.__rows;
            const picked = source.match(/columns=\\[(.*?)\\]/)?.[1].split(",").map((n) => n.trim().slice(1, -1)) ?? __rows[0];
            const cell = (tag, r) => (name, c) => "<" + tag + ' data-cell="' + r + "," + c + '" style="text-align:left">' + __rows[r][__rows[0].indexOf(name)] + "</" + tag + ">";
            const row = (tag, r) => "<tr>" + picked.map(cell(tag, r)).join("") + "</tr>";
            const body = __rows.slice(1).map((_, i) => row("td", i + 1)).join("");
            return {
              html: '<span class="scroll"><table><thead>' + row("th", 0) + "</thead><tbody>" + body + "</tbody></table></span>",
              errors: [], cells: picked.length * __rows.length, text: 4, columns: picked,
            };
          }
          if (source.startsWith("@table(")) {
            return { html: '<span class="scroll"><table data-n="' + file.data + '"><thead><tr><th data-cell="0,0">m</th></tr></thead><tbody><tr><td data-cell="1,0">**1**</td></tr></tbody></table></span>', errors: [], cells: window.__cells ?? 2, text: 4, columns: ["m"] };
          }
          // A test can ask for drawings of 40 MiB, two past the budget.
          const filler = file.huge ? "<!--" + "x".repeat(40 * 1024 * 1024) + "-->" : "";
          return { html: '<svg class="chart-drawn" data-n="' + file.data + '" viewBox="0 0 100 60" width="50%">' + filler + '</svg>', errors: [] };
        }
        if (cmd === "print_pdf") {
          // A test can hold the answer, as a slow print would.
          await window.__printHeld;
          return exported(__args[cmd], preset("printWarnings", []));
        }
        if (cmd === "documents_under") return window.__under ?? [];
        if (cmd === "images_under") return window.__images ?? [];
        if (cmd === "data_under") return window.__data ?? [];
        if (cmd === "search_folder") return window.__hits ?? [];
        if (cmd === "create_document") return args.dir + "/Untitled.rin";
        if (cmd === "rename_document" || cmd === "rename_file") {
          if (args.name.includes("/")) throw "“" + args.name + "” cannot be a file name.";
          return args.path.replace(/[^/]*$/, /\.rin$/i.test(args.name) ? args.name : args.name + ".rin");
        }
        if (cmd === "list_folder") return window.__folders?.[args.dir] ?? { folders: [], documents: window.__docs ?? [] };
        if (cmd === "drop_info") return window.__dropInfo ?? { text: null, copy: false };
        if (cmd === "image_src" && window.__imageSrc) return window.__imageSrc(args);
        if (cmd === "image_src" && args.path === "shown.png") return { src: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", size: [1, 1] };
        if (cmd === "image_src") throw "unavailable";
        return null;
      } },
      webviewWindow: { getCurrentWebviewWindow: () => ({ label: preset("label", "main"), listen: async (name, cb) => { (__listeners[name] ??= []).push(cb); return () => {}; } }) },
      dialog: { save: async (options) => { __calls.push("dialog_save"); __args.dialog_save = options; return preset("savePath", "/docs/report.rin"); }, open: async () => { __calls.push("dialog_open"); return window.__openPath ?? null; }, message: async (message) => { __args.dialog_message = message; document.activeElement?.blur(); return preset("answer", "Ok"); } },
      // As the opener's default scope: web, mail and phone links.
      opener: { openUrl: async (url) => {
        __calls.push("open_url");
        __args.open_url = url;
        if (!/^(https?|mailto|tel):/.test(url)) throw "Not allowed to open url " + url;
      } },
    };` });
  async function reloadApp(presets = {}) {
    await evaluate(`sessionStorage.clear(); Object.entries(${JSON.stringify(presets)}).forEach(([k, v]) => sessionStorage.setItem(k, JSON.stringify(v)))`);
    await send("Page.reload");
    for (let i = 0; i < 100; i++) {
      const ready = await evaluate("typeof wasmBindings !== 'undefined' && !!document.querySelector('.editor .b') && !!window.__listeners?.['tauri://drag-drop']").catch(() => false);
      if (ready) break;
      await sleep(100);
    }
    await sleep(100);
    await evaluate("document.querySelector('.editor').focus()");
  }
  const calls = (...names) => `__calls.filter(c => ${JSON.stringify(names)}.includes(c)).join()`;
  await reloadApp();

  console.log("links (in the app)");
  await test("cmd-clicking a web link opens it with the opener", "See [x](https://x.org/a).‸", async () => {
    await evaluate("window.open = () => { window.__tab = true; }; __calls.length = 0");
    await cmdClick('[data-href="https://x.org/a"]');
    await sleep(50);
    await expectEq(`${calls("open_url")} + (window.__tab ? ",tab" : "")`, "open_url");
  }, "See [x](https://x.org/a).‸");
  await test("a link the opener refuses is not opened another way", "See [x](file:///etc/hosts).‸", async () => {
    await evaluate("window.open = () => { window.__tab = true; }; __calls.length = 0");
    await cmdClick('[data-href="file:///etc/hosts"]');
    await sleep(50);
    await expectEq(`${calls("open_url")} + (window.__tab ? ",tab" : "")`, "open_url");
    await expectEq("__args.dialog_message", "file:///etc/hosts: Not allowed to open url file:///etc/hosts");
    await evaluate("document.querySelector('.editor').focus()");
  }, "See [x](file:///etc/hosts).‸");

  console.log("images (in the app)");
  await test("a pasted image is saved, then linked after the paragraph", "one tw|o\n\nthree", async () => {
    await pasteImage("shot 1.png");
    await sleep(100);
    await expectEq(calls("write_file", "save_image", "keep_assets"), "write_file,save_image,keep_assets");
    // Linked, the copy is no longer one to take back.
    await expectEq("JSON.stringify(__args.keep_assets.paths)", JSON.stringify(["assets/shot 1.png"]));
  }, "one two\n\n@img(\"assets/shot 1.png\")|\n\nthree");
  await test("a dropped image is linked where it lands", "first\n\nsecond", async () => {
    await evaluate(`(() => {
      const r = document.querySelector(".editor .b").getBoundingClientRect();
      __listeners["tauri://drag-drop"][0]({ payload: {
        paths: ["/pics/chart.png"],
        position: { x: (r.left + 5) * devicePixelRatio, y: (r.top + 5) * devicePixelRatio },
      } });
    })()`);
    await sleep(100);
  }, "first\n\n@img(\"chart.png\")|\n\nsecond");
  await test("a word dragged within the editor moves where it is dropped", "alpha |beta| gamma delta\n\none **two** three", async () => {
    await evaluate(`(() => {
      document.querySelector(".editor").dispatchEvent(new DragEvent("dragstart", { bubbles: true }));
      // Just past the end of the first line.
      const b = document.querySelector(".editor .b");
      const range = document.createRange();
      range.selectNodeContents(b);
      const r = range.getClientRects()[range.getClientRects().length - 1];
      __listeners["tauri://drag-drop"][0]({ payload: { paths: [], position: { x: r.right + 5, y: r.top + r.height / 2 } } });
    })()`);
    await sleep(100);
  }, "alpha gamma delta |beta|\n\none **two** three");
  const dropAfterFirstLine = `(() => {
    const range = document.createRange();
    range.selectNodeContents(document.querySelector(".editor .b"));
    const r = range.getClientRects()[range.getClientRects().length - 1];
    __listeners["tauri://drag-drop"][0]({ payload: { paths: [], position: { x: r.right + 5, y: r.top + r.height / 2 } } });
  })()`;
  await test("a word dragged with Option held is copied", "alpha |beta| gamma", async () => {
    await evaluate(`window.__dropInfo = { text: "beta", copy: true }; document.querySelector(".editor").dispatchEvent(new DragEvent("dragstart", { bubbles: true }))`);
    await evaluate(dropAfterFirstLine);
    await sleep(100);
    await evaluate("window.__dropInfo = null");
  }, "alpha beta gamma |beta|");
  await test("text dragged from another app goes where it is dropped", "alpha|\n\nbeta", async () => {
    await evaluate(`window.__dropInfo = { text: "**new**", copy: false }`);
    await evaluate(dropAfterFirstLine);
    await sleep(100);
    await evaluate("window.__dropInfo = null");
  }, "alpha |**new**|\n\nbeta");
  // Where the window doesn't take text drops (Linux), the page's own drop
  // event carries them.
  const htmlDropAfterFirstLine = (text) => `(() => {
    const range = document.createRange();
    range.selectNodeContents(document.querySelector(".editor .b"));
    const r = range.getClientRects()[range.getClientRects().length - 1];
    const dt = new DataTransfer();
    dt.setData("text/plain", ${JSON.stringify(text)});
    document.querySelector(".editor .b").dispatchEvent(new DragEvent("drop", {
      bubbles: true, cancelable: true, dataTransfer: dt, clientX: r.right + 5, clientY: r.top + r.height / 2,
    }));
  })()`;
  await test("text dropped on the page from another app goes where it lands", "alpha|\n\nbeta", async () => {
    await evaluate(htmlDropAfterFirstLine("**new**"));
    await sleep(100);
  }, "alpha |**new**|\n\nbeta");
  await test("a word dragged within the page moves where it is dropped", "|beta| alpha\n\ngamma", async () => {
    await evaluate(`document.querySelector(".editor").dispatchEvent(new DragEvent("dragstart", { bubbles: true }))`);
    await evaluate(htmlDropAfterFirstLine("beta"));
    await sleep(100);
  }, "alpha |beta|\n\ngamma");
  await test("Insert > Image picks a file and links it", "first|\n\nsecond", async () => {
    await evaluate(`window.__openPath = "/pics/plot.png"; __listeners["menu"][0]({ payload: "insert_image" })`);
    await sleep(100);
    await evaluate("window.__openPath = null");
  }, "first\n\n@img(\"plot.png\")|\n\nsecond");

  await test("Format › Superscript wraps the selection", "CO2 and m|2|", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "superscript" })`);
    await sleep(30);
  }, "CO2 and m^|2|^");
  await test("Format › Subscript takes its markers off again", "CO~|2|~", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "subscript" })`);
    await sleep(30);
  }, "CO|2|");
  await test("Format › Clear Formatting unstyles the selection", "|**bold**, ==hi== and [*link*](u)|", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "clear_formatting" })`);
    await sleep(30);
  }, "|bold, hi and [link](u)|");
  await test("Edit › Select Line, twice, takes the next line too", "fir‸st line\nsecond\nthird", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "select_line" })`);
    await sleep(30);
    await evaluate(`__listeners["menu"][0]({ payload: "select_line" })`);
    await sleep(30);
  }, "|first line\nsecond|\nthird");
  await test("Edit › Select Word selects the word at the caret", "a **bo‸ld** word", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "select_word" })`);
    await sleep(30);
  }, "a **|bold|** word");
  await test("Format › Numbered List numbers the selected lines", "|one\ntwo|\n\nafter", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "numbered_list" })`);
    await sleep(30);
  }, "1. |one\n2. two|\n\nafter");
  await test("Format › Task List replaces a bulleted list's markers", "- a\n- b|", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "task_list" })`);
    await sleep(30);
  }, "- a\n- [ ] b|");
  await test("Format › Quote takes a quote off again", "> quo|ted", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "quote" })`);
    await sleep(30);
  }, "quo|ted");

  console.log("clicking rendered elements");
  // Waits up to a second for the `i`th element matching `sel` (a formula is
  // drawn once typeset); returns an expression for it.
  const shown = async (sel, i = 0) => {
    const find = `document.querySelectorAll(${literal(sel)})[${i}]`;
    await waitFor(`!!${find}`);
    if (!(await evaluate(`!!${find}`))) throw new Error(`never shown: ${sel}`);
    return find;
  };
  // Throws unless the element `find` is within the editor's view.
  const inView = async (find) => {
    const ok = await evaluate(`(() => {
      const r = ${find}.getBoundingClientRect();
      const v = document.querySelector('.editor').parentElement.getBoundingClientRect();
      return r.top >= v.top && r.bottom <= v.bottom;
    })()`);
    if (!ok) throw new Error(`out of view: ${find}`);
  };
  // The viewport point `at(r)` gives for the rect `r` of the `i`th element
  // matching `sel`, once it is shown.
  const pointIn = async (sel, { i = 0, at = (r) => [r.left + r.width / 2, r.top + r.height / 2] } = {}) => {
    const find = await shown(sel, i);
    const r = await evaluate(`(() => { const r = ${find}.getBoundingClientRect(); return { left: r.left, top: r.top, right: r.right, bottom: r.bottom, width: r.width, height: r.height }; })()`);
    return at(r);
  };
  // A press (`mousePressed`) or release (`mouseReleased`) at the viewport
  // point `[x, y]`.
  const mouseAt = (type, [x, y], { clickCount = 1, modifiers = 0, button = "left", buttons = type === "mousePressed" ? 1 : 0 } = {}) =>
    send("Input.dispatchMouseEvent", { type, x, y, button, buttons, clickCount, modifiers });
  // A real press and release at the point `pointIn` gives; returns it.
  const clickIn = async (sel, { i, at, modifiers = 0, clickCount = 1 } = {}) => {
    const p = await pointIn(sel, { i, at });
    // Held a moment, as a hand does: what the press did is seen before the release.
    await mouseAt("mousePressed", p, { modifiers, clickCount });
    await sleep(30);
    await mouseAt("mouseReleased", p, { modifiers, clickCount });
    await sleep(50);
    return p;
  };
  const cmd = process.platform === "darwin" ? 4 : 2;
  const selection = "Array.from(wasmBindings.rinee_selection()).join()";
  await test("clicking a formula edits it, before its closing $", "Ở đây $drawn$ và 😀.‸", async () => {
    await clickIn(".w.math");
    await expectEq("document.querySelectorAll('.w.math').length", 0);
    await type("x");
  }, "Ở đây $drawnx‸$ và 😀.");
  await test("a formula is edited the same wherever it is clicked", "$drawn$ end‸", async () => {
    await clickIn(".w.math", { at: (r) => [r.left + 1, r.top + 1] });
    await expectEq(selection, "6,6");
    await evaluate("wasmBindings.rinee_select(11, 11)");
    await clickIn(".w.math", { at: (r) => [r.right - 1, r.bottom - 1] });
  }, "$drawn‸$ end");
  await test("clicking a displayed formula edits the end of its last line", "Intro\n\n@math()\ndrawn +\n  ∑ α\n@end(math)\n\nEnd‸", async () => {
    await clickIn(".w.math.display");
    await type("!");
  }, "Intro\n\n@math()\ndrawn +\n  ∑ α!‸\n@end(math)\n\nEnd");
  await test("clicking a labeled figure edits its source, before its closing delimiter", "@img(\"shown.png\", width=\"50%\") {#a}\n\nEnd‸", async () => {
    await clickIn(".w.img img");
    await expectEq("document.querySelectorAll('.w.img').length", 0);
  }, "@img(\"shown.png\", width=\"50%\") {#a‸}\n\nEnd");
  await test("a figure shows its number and caption under its image, markup kept", "@img(\"shown.png\", caption=@format(A *cat*))\n\nEnd‸", async () => {
    await expectEq("document.querySelector('.w.img .caption').innerText", "Figure 1: A cat");
    await expectEq("document.querySelector('.w.img .caption em').innerText", "cat");
  }, "@img(\"shown.png\", caption=@format(A *cat*))\n\nEnd‸");
  const refers = (between) => `@img("shown.png", caption=@format(As @ref(b)[^n]))\n\n${between}‸\n\n@img("shown.png") {#b}\n\n[^n]: Note`;
  await test("a figure's caption shows what it refers to, and follows its number", refers(""), async () => {
    const shown = "[...document.querySelectorAll('.w.img .caption [data-ref]')].map((e) => e.dataset.ref).join()";
    await expectEq(shown, "Figure 2,1");
    await type("@img(\"shown.png\")");
    await expectEq(shown, "Figure 3,1");
  }, refers("@img(\"shown.png\")"));
  await test("clicking a figure's caption edits its source", "@img(\"shown.png\", caption=@format(A *cat*))\n\nEnd‸", () => clickIn(".w.img .caption em"), "@img(\"shown.png\", caption=@format(A *cat*)‸)\n\nEnd");
  await test("a figure set by its height is as wide as its shape makes it, and smaller as a whole to fit", "@img(\"shown.png\", height=\"1in\")\n\n@img(\"shown.png\", height=\"40in\")\n\nEnd‸", async () => {
    const box = (i) => `(() => { const r = document.querySelectorAll('.w.img img')[${i}].getBoundingClientRect(); return [Math.round(r.width), Math.round(r.height)].join(); })()`;
    await expectEq(box(0), "96,96");
    const [w, h] = (await evaluate(box(1))).split(",").map(Number);
    const column = await evaluate("Math.round(document.querySelectorAll('.b.figure')[1].getBoundingClientRect().width)");
    if (!(w === h && w > 96 && w <= column)) throw new Error(`a 1:1 image 40in high: ${w}x${h}, column ${column}`);
  }, "@img(\"shown.png\", height=\"1in\")\n\n@img(\"shown.png\", height=\"40in\")\n\nEnd‸");
  await test("a figure sized in em is set again when the font size changes", "---\nfontsize: 11pt\n---\n@img(\"shown.png\", width=\"2em\")\n\nEnd‸", async () => {
    const width = "Math.round(document.querySelector('.w.img img').getBoundingClientRect().width)";
    await expectEq(width, 29);
    await evaluate("document.querySelector('.editor').focus(); wasmBindings.rinee_select(14, 16)");
    await type("22");
    await evaluate("wasmBindings.rinee_select(58, 58)");
    await sleep(80);
    await expectEq(width, 59);
  }, "---\nfontsize: 22pt\n---\n@img(\"shown.png\", width=\"2em\")\n\nEnd‸");
  await test("clicking a figure edits its source", "@img(\"shown.png\", caption=\"Ảnh\")\n\nEnd‸", () => clickIn(".w.img img"), "@img(\"shown.png\", caption=\"Ảnh\"‸)\n\nEnd");
  const chart = "@chart(\"s.csv\", x=\"m\", caption=\"Sales\") {#fig-s}\n@bar(\"v\")\n@end(chart)";
  await test("a chart is drawn away from the caret, numbered as a figure", `@img("shown.png")\n\n${chart}\n\nSee @ref(fig-s).‸`, async () => {
    await expectEq("document.querySelectorAll('.w.chart svg.chart-drawn').length", 1);
    await expectEq("document.querySelector('.w.chart .caption').textContent", "Figure 2: Sales");
    await expectEq("document.querySelector('.ref[data-ref]').dataset.ref", "Figure 2");
  }, `@img("shown.png")\n\n${chart}\n\nSee @ref(fig-s).‸`);
  await test("clicking a chart edits its source, before its closer's parenthesis", `${chart}\n\nEnd‸`, async () => {
    await clickIn(".w.chart svg");
    await expectEq("document.querySelectorAll('.w.chart').length", 0);
  }, `${chart.slice(0, -1)}‸)\n\nEnd`);
  const plot = "@plot(xmin=-1, xmax=1, caption=\"Lines\") {#fig-p}\nf(x) = x\n@end(plot)";
  await test("a plot is drawn away from the caret, numbered as a figure", `@img("shown.png")\n\n${plot}\n\nSee @ref(fig-p).‸`, async () => {
    await expectEq("document.querySelectorAll('.w.chart svg.chart-drawn').length", 1);
    await expectEq("document.querySelector('.w.chart .caption').textContent", "Figure 2: Lines");
    await expectEq("document.querySelector('.ref[data-ref]').dataset.ref", "Figure 2");
  }, `@img("shown.png")\n\n${plot}\n\nSee @ref(fig-p).‸`);
  await test("clicking a plot edits its source, before its closer's parenthesis", `${plot}\n\nEnd‸`, async () => {
    await clickIn(".w.chart svg");
    await expectEq("document.querySelectorAll('.w.chart').length", 0);
  }, `${plot.slice(0, -1)}‸)\n\nEnd`);
  const nowhere = "@plot(xmin=-1, xmax=1)\nf(x) = x\ng(x) = @sqrt(-1 - x^2)\n@end(plot)";
  await test("a plot's sampling warnings are counted, and it is drawn", `${nowhere}\n\nEnd‸`, async () => {
    await expectEq("document.querySelectorAll('.w.chart svg.chart-drawn').length", 1);
    await expectEq("document.querySelector('.status-problems')?.textContent ?? 'none'", "1 warning");
    await evaluate("document.querySelector('.status-problems').click()");
    await sleep(30);
    await expectEq("document.querySelector('.status-msg').textContent", "Line 3: no sampled x between -1 and 1 gives `g` a real value");
  }, `${nowhere.slice(0, nowhere.indexOf("g(x)"))}|g|${nowhere.slice(nowhere.indexOf("g(x)") + 1)}\n\nEnd`);
  const wrong = "@plot(xmin=-1, xmax=1, caption=\"Lines\")\nf(x) = y\n@end(plot)\n\nEnd‸";
  await test("a plot with an error shows its source, saying why, and its caption under it", wrong, async () => {
    await sleep(30);
    await expectEq("document.querySelectorAll('.w.chart').length", 0);
    await expectEq("document.querySelector('.chart-error')?.title.split(';')[0]", "`y` isn't defined");
    await expectEq("getComputedStyle(document.querySelector('.b.plot'), '::after').content", '"Figure 1: Lines"');
    await expectEq("getComputedStyle(document.querySelector('.b.plot .src')).textAlign", "left");
  }, wrong);
  await test("a chart whose file can't be read shows its source, saying why", "@chart(\"missing.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n\nEnd‸", async () => {
    await sleep(50);
    await expectEq("document.querySelectorAll('.w.chart').length", 0);
    await expectEq("document.querySelector('.chart-error').title", "can't read the file `missing.csv`");
  }, "@chart(\"missing.csv\", x=\"m\")\n@bar(\"v\")\n@end(chart)\n\nEnd‸");
  await test("a chart is drawn again from its file when the window is back in front, shown meanwhile", `${chart}\n\nEnd‸`, async () => {
    const asked = () => evaluate("__calls.filter(c => c === 'render_chart').length");
    await expectEq("document.querySelector('.w.chart svg').dataset.n", "1");
    const before = await asked();
    await evaluate("window.__chartData = 2; window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await expectEq("document.querySelector('.w.chart svg').dataset.n", "2");
    if ((await asked()) !== before + 1) throw new Error(`asked ${await asked() - before} times`);
    await evaluate("window.__chartData = 1");
  }, `${chart}\n\nEnd‸`);
  const reads = () => evaluate("__calls.filter(c => c === 'read_data_files').length");
  // The files as they are at first: what a test before this one left goes.
  const fresh = async () => {
    await evaluate("window.__chartData = 1; window.dispatchEvent(new Event('focus'))");
    await sleep(80);
  };
  const numbers = "[...document.querySelectorAll('.w.chart svg')].map(s => s.dataset.n).join()";
  const costs = chart.replace("Sales", "Costs").replace(" {#fig-s}", "").replace("@bar", "@scatter");
  await test("a chart edited is drawn again without reading its file, which charts share", `${chart}\n\n${costs}\n\nEnd‸`, async () => {
    await fresh();
    await expectEq(numbers, "1,1");
    const before = await reads();
    await evaluate(`window.__chartData = 2; document.querySelector('.editor').focus(); wasmBindings.rinee_select(${chart.indexOf("Sales")}, ${chart.indexOf("Sales") + 5})`);
    await type("Gains");
    await evaluate(`wasmBindings.rinee_select(${chart.length + costs.length + 7}, ${chart.length + costs.length + 7})`);
    await sleep(80);
    await expectEq(numbers, "1,1");
    if ((await reads()) !== before) throw new Error(`read ${await reads() - before} times`);
    await evaluate("window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await expectEq(numbers, "2,2");
    if ((await reads()) !== before + 1) throw new Error(`read ${await reads() - before} times`);
    await expectEq("__reads.at(-1).join()", "s.csv");
    await evaluate("window.__chartData = 1");
  }, `${chart.replace("Sales", "Gains")}\n\n${costs}\n\nEnd‸`);
  await test("charts of one file change together, once the last is drawn", `${chart}\n\n${costs}\n\nEnd‸`, async () => {
    await fresh();
    await expectEq(numbers, "1,1");
    await evaluate("window.__chartData = 2; window.__chartHeld = { caption: 'Costs', until: new Promise(r => window.__letGo = r) }; window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await expectEq(numbers, "1,1");
    await evaluate("window.__letGo(); window.__chartHeld = undefined; window.__chartData = 1");
    await sleep(80);
    await expectEq(numbers, "2,2");
  }, `${chart}\n\n${costs}\n\nEnd‸`);
  const data = "@table(\"s.csv\", caption=@format(The *numbers*)) {#tbl-s}";
  await test("a file's table is drawn under its caption, and changes with the charts of its file", `${chart}\n\n${data}\n\nSee @ref(tbl-s).‸`, async () => {
    await fresh();
    await expectEq("document.querySelector('.w.table .caption').innerText", "Table 1: The numbers");
    await expectEq("document.querySelector('.w.table td').textContent", "**1**");
    await expectEq("document.querySelector('.ref[data-ref]').dataset.ref", "Table 1");
    const shown = "document.querySelector('.w.chart svg').dataset.n + document.querySelector('.w.table table').dataset.n";
    await expectEq(shown, "11");
    await evaluate("window.__chartData = 2; window.__chartHeld = { caption: 'numbers', until: new Promise(r => window.__letGo = r) }; window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await expectEq(shown, "11");
    await evaluate("window.__letGo(); window.__chartHeld = undefined; window.__chartData = 1");
    await sleep(80);
    await expectEq(shown, "22");
    await expectEq("__reads.at(-1).join()", "s.csv");
  }, `${chart}\n\n${data}\n\nSee @ref(tbl-s).‸`);
  // Seven of 20,000 cells: the document's tables draw 100,000 in all.
  const many = new Array(6).fill('@table("s.csv")').join("\n\n");
  await test("a table past what a document's tables may draw shows its source, until it fits", `${many}\n\n@table("s.csv", align=[left])\n\nEnd‸`, async () => {
    await evaluate("window.__cells = 20000");
    await fresh();
    await expectEq("document.querySelectorAll('.w.table').length", 5);
    await expectEq("document.querySelectorAll('.b.table .chart-error').length", 2);
    await expectEq("document.querySelector('.chart-error').title.split(';')[0]", "`s.csv` doesn't fit in the 100,000 cells a document's tables may draw from files");
    await expectEq("document.querySelector('.status').textContent.includes('2 errors')", true);
    await evaluate("window.__cells = 10");
    await fresh();
    await expectEq("document.querySelectorAll('.w.table').length", 7);
    await expectEq("document.querySelector('.status').textContent.includes('error')", false);
    await evaluate("window.__cells = undefined");
  }, `${many}\n\n@table("s.csv", align=[left])\n\nEnd‸`);
  const absent = "@table(\"missing.csv\")";
  await test("a table whose file can't be read shows its source, saying why", `${absent}\n\nEnd‸`, async () => {
    await sleep(50);
    await expectEq("document.querySelectorAll('.w.table').length", 0);
    await expectEq("document.querySelector('.b.table .chart-error').title", "can't read the file `missing.csv`");
  }, `${absent}\n\nEnd‸`);
  // The one put back asks for no drawing itself: it shows what is wrong.
  await test("a chart put back is drawn from the file as it is now, with the others", `${chart}\n\n${costs}\n\nEnd‸`, async () => {
    await evaluate("window.__chartBroken = true");
    await fresh();
    await expectEq("document.querySelectorAll('.chart-error').length", 2);
    await evaluate(`document.querySelector('.editor').focus(); wasmBindings.rinee_select(${chart.length + 2}, ${chart.length + costs.length + 4})`);
    await key("Backspace");
    await evaluate("window.__chartBroken = false; window.__chartData = 2; window.__chartHeld = { caption: 'Sales', until: new Promise(r => window.__letGo = r) }; window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await evaluate(`__listeners["menu"][0]({ payload: "undo" })`);
    const end = chart.length + costs.length + 7;
    await evaluate(`wasmBindings.rinee_select(${end}, ${end})`);
    await sleep(80);
    await evaluate("window.__letGo(); window.__chartHeld = undefined; window.__chartData = 1");
    await sleep(80);
    await expectEq(numbers, "2,2");
  }, `${chart}\n\n${costs}\n\nEnd‸`);
  await test("while a file is read, what changes is read after it, once", `${chart}\n\nEnd‸`, async () => {
    await fresh();
    await expectEq(numbers, "1");
    const before = await reads();
    await evaluate("window.__readHeld = new Promise(r => window.__letGo = r); for (let i = 0; i < 4; i++) window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    if ((await reads()) !== before + 1) throw new Error(`read ${await reads() - before} times at once`);
    await expectEq(numbers, "1");
    await evaluate("window.__chartData = 3; window.__readHeld = undefined; window.__letGo()");
    await sleep(120);
    if ((await reads()) !== before + 2) throw new Error(`read ${await reads() - before} times`);
    await expectEq(numbers, "3");
    await evaluate("window.__chartData = 1");
  }, `${chart}\n\nEnd‸`);
  await test("a reading that fails is said of the charts, until one succeeds", `${chart}\n\nEnd‸`, async () => {
    const problems = "document.querySelector('.status-problems')?.textContent ?? 'none'";
    await evaluate("window.__readFails = true; window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await expectEq(problems, "1 error");
    await expectEq("document.querySelector('.chart-error').title", "the disk is gone");
    await evaluate("window.__readFails = false; window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await expectEq(problems, "none");
    await expectEq(numbers, "1");
  }, `${chart}\n\nEnd‸`);
  await test("a plot isn't drawn again when the window is back in front, reading no file", `${chart}\n\n${plot}\n\nEnd‸`, async () => {
    const asked = () => evaluate("__calls.filter(c => c === 'render_chart').length");
    await expectEq("document.querySelectorAll('.w.chart svg.chart-drawn').length", 2);
    const before = await asked();
    await evaluate("window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    if ((await asked()) !== before + 1) throw new Error(`asked ${await asked() - before} times`);
    await expectEq("document.querySelectorAll('.w.chart svg.chart-drawn').length", 2);
  }, `${chart}\n\n${plot}\n\nEnd‸`);
  const wider = plot.replace("xmax=1", "xmax=2");
  await test("a plot on its way isn't asked for again when the window is back in front", `${plot}\n\nEnd‸`, async () => {
    const asked = () => evaluate("__calls.filter(c => c === 'render_chart').length");
    await expectEq("document.querySelectorAll('.w.chart svg.chart-drawn').length", 1);
    await evaluate("window.__plotHeld = new Promise(r => window.__letPlotGo = r); undefined");
    const before = await asked();
    const at = plot.indexOf("xmax=1") + 5;
    await evaluate(`document.querySelector('.editor').focus(); wasmBindings.rinee_select(${at}, ${at + 1})`);
    await type("2");
    await evaluate(`wasmBindings.rinee_select(${wider.length + 5}, ${wider.length + 5})`);
    await sleep(80);
    await evaluate("window.dispatchEvent(new Event('focus')); window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await evaluate("window.__letPlotGo(); window.__plotHeld = undefined");
    await sleep(80);
    if ((await asked()) !== before + 1) throw new Error(`asked ${await asked() - before} times`);
    await expectEq("document.querySelectorAll('.w.chart svg.chart-drawn').length", 1);
  }, `${wider}\n\nEnd‸`);
  const onLetter = "---\npaper: letter\n---\n" + chart + "\n\nEnd";
  await test("a chart is drawn again on the paper the front matter changes to", `---\npaper: a4\n---\n${chart}\n\nEnd‸`, async () => {
    const asked = () => evaluate("__calls.filter(c => c === 'render_chart').length");
    await expectEq("document.querySelectorAll('.w.chart svg').length", 1);
    const before = await asked();
    await evaluate("document.querySelector('.editor').focus(); wasmBindings.rinee_select(11, 13)");
    await type("letter");
    await evaluate(`wasmBindings.rinee_select(${onLetter.length}, ${onLetter.length})`);
    await sleep(80);
    if ((await asked()) !== before + 1) throw new Error(`asked ${await asked() - before} times`);
    await expectEq("document.querySelectorAll('.w.chart svg').length", 1);
  }, onLetter + "‸");
  await test("a chart's file's errors are counted until the file is fixed", `${chart}\n\nEnd‸`, async () => {
    const problems = "document.querySelector('.status-problems')?.textContent ?? 'none'";
    await expectEq("document.querySelectorAll('.w.chart svg').length", 1);
    await evaluate("window.__chartBroken = true; window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await expectEq(problems, "1 error");
    await expectEq("document.querySelectorAll('.chart-error').length", 1);
    await evaluate("window.__chartBroken = false; window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await expectEq(problems, "none");
    await expectEq("document.querySelectorAll('.w.chart svg').length", 1);
  }, `${chart}\n\nEnd‸`);
  const two = `${chart}\n\n@chart("s.csv", x="m", caption="Costs")\n@bar("v")\n@end(chart)\n\nEnd‸`;
  await test("a chart past the drawings' budget shows as written, until drawn smaller", two, async () => {
    const drawn = "document.querySelectorAll('.w.chart svg.chart-drawn').length";
    await expectEq(drawn, 2);
    await evaluate("window.__chartHuge = true; window.dispatchEvent(new Event('focus'))");
    await sleep(300);
    await evaluate("window.__chartHuge = false");
    await expectEq(drawn, 1);
    await expectEq("document.querySelectorAll('.w.chart').length", 1);
    await evaluate("window.dispatchEvent(new Event('focus'))");
    await sleep(80);
    await expectEq(drawn, 2);
  }, two);
  await test("of adjacent rendered elements, the one clicked is edited", "$drawn$\n@img(\"shown.png\")\n$drawn$‸", async () => {
    await clickIn(".w.img img");
    await expectEq(selection, "24,24");
    await clickIn(".w.math", { i: 1 });
    await expectEq(selection, "32,32");
    await clickIn(".w.math");
  }, "$drawn‸$\n@img(\"shown.png\")\n$drawn$");
  await test("shift-clicking a formula selects all of it", "a‸bc $drawn$ def", () => clickIn(".w.math", { modifiers: 8 }), "a|bc $drawn$| def");
  // The view follows the selection's moving end, not its other end below.
  const below = "$drawn$ top\n\n" + "p\n\n".repeat(60) + "End";
  await test("a formula shift-clicked far above the caret stays in view", below + "‸", async () => {
    await shown(".w.math");
    await evaluate("document.querySelector('.editor').parentElement.scrollTop = 0");
    await clickIn(".w.math", { modifiers: 8 });
    await inView("document.querySelector('.mathsrc')");
  }, "‸" + below + "‸");
  await test("shift-clicking a formula in a table selects all of the table", "a‸bc\n\n@table()\n@header(a; $drawn$)\n@row(1; 2)\n@end(table)\n\nEnd", () => clickIn(".w.table .w.math", { modifiers: 8 }), "a‸bc\n\n@table()\n@header(a; $drawn$)\n@row(1; 2)\n@end(table)‸\n\nEnd");
  await test("shift-clicking a formula from outside the editor only edits it", "a‸bc $drawn$ def", async () => {
    await evaluate("document.activeElement.blur()");
    await clickIn(".w.math", { modifiers: 8 });
  }, "abc $drawn‸$ def");
  // Drawn at the bottom of the view, a formula whose source is much
  // taller: the caret at its end is scrolled to.
  const tall = "p\n\n".repeat(30) + `@math()\n${Array.from({ length: 40 }, (_, i) => "drawn" + i).join("\n")}\n@end(math)\n\nEnd`;
  await test("a formula clicked shows its source with the caret in view", tall + "‸", async () => {
    const find = await shown(".w.math.display");
    await evaluate(`(() => {
      const s = document.querySelector('.editor').parentElement;
      s.scrollTop += ${find}.getBoundingClientRect().bottom - s.getBoundingClientRect().bottom + 10;
    })()`);
    await clickIn(".w.math.display");
    await inView("getSelection().getRangeAt(0)");
  }, tall.replace("drawn39", "drawn39‸"));
  await test("clicking a formula closes the completion being typed elsewhere", "# Intro {#sec-intro}\n\n$drawn$\n\nSee ‸", async () => {
    await type("@ref(s");
    await shown(".completion");
    await clickIn(".w.math");
    await expectEq("document.querySelectorAll('.completion').length", 0);
  }, "# Intro {#sec-intro}\n\n$drawn‸$\n\nSee @ref(s)");
  // A selection's moving end on a blank line measures nothing: the view
  // follows that end's line, not the selection's other end below.
  const blanks = "top\n\n\n\n" + "p\n\n".repeat(60) + "End";
  await test("extending a selection up to a blank line keeps that line in view", blanks + "‸", async () => {
    await evaluate(`wasmBindings.rinee_select(${Buffer.byteLength(blanks)}, 6)`);
    await evaluate("document.querySelector('.editor').parentElement.scrollTop = 0");
    await key("ArrowUp", { shift: true });
    await sleep(50);
    await inView("document.querySelectorAll('.editor .b.blank')[1]");
  }, blanks.replace("\n\n\n\np", "\n\n‸\n\np") + "‸");
  await test("double-clicking a formula edits it, selecting nothing", "Intro\n\n@math()\ndrawn +\n  ∑ α\n@end(math)\n\nEnd‸", async () => {
    const [x, y] = await clickIn(".w.math.display");
    const mouse = (type, buttons) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons, clickCount: 2 });
    await mouse("mousePressed", 1);
    await sleep(30);
    await mouse("mouseReleased", 0);
    await sleep(50);
  }, "Intro\n\n@math()\ndrawn +\n  ∑ α‸\n@end(math)\n\nEnd");
  // Only the press completing a double-click keeps the caret: a third
  // selects the source's line, as on any text.
  await test("a triple-click on a formula is a triple-click on its source", "Intro\n\n@math()\ndrawn\n@end(math)\n\nEnd‸", async () => {
    const [x] = await clickIn(".w.math.display");
    const at = await evaluate(`(() => { const r = document.querySelector('.b.mathblock').getBoundingClientRect(); return r.top + r.height / 2; })()`);
    const mouse = (type, buttons, clickCount) => send("Input.dispatchMouseEvent", { type, x, y: at, button: "left", buttons, clickCount });
    await mouse("mousePressed", 1, 2);
    await mouse("mouseReleased", 0, 2);
    await mouse("mousePressed", 1, 3);
    await mouse("mouseReleased", 0, 3);
    await sleep(50);
  }, "Intro\n\n@math()\n‸drawn\n‸@end(math)\n\nEnd");
  const wide = `@table(caption=@format(A *cap*), align=[left, right, right]) {#t}\n@header(Tool; Time; <)\n@header(^; Idle; Busy)\n@row(${"w".repeat(300)}; 1;\n  two\n  lines)\n@row(^; ^; ^)\n@row(x; 2; 3; 4; 5)\nno row\n@end(table)\n\nEnd‸`;
  await test("a table is drawn with its caption above, its header and its merged cells", wide, async () => {
    const box = (sel) => `document.querySelector('.w.table ${sel}').getBoundingClientRect()`;
    await expectEq("document.querySelector('.w.table .caption').innerText", "Table 1: A cap");
    await expectEq(`${box(".caption")}.bottom <= ${box("table")}.top`, true);
    await expectEq("document.querySelectorAll('.w.table thead tr').length + ',' + document.querySelectorAll('.w.table tbody tr').length", "2,3");
    await expectEq("[...document.querySelectorAll('.w.table th')].map(c => c.colSpan + 'x' + c.rowSpan).join(' ')", "1x2 2x1 1x1 1x1");
    // A long word breaks to stay in the page's column; line breaks in the
    // source are spaces; a row all joined to others is a line high.
    await expectEq(`${box("table")}.width <= ${box(".scroll")}.width + 1`, true);
    await expectEq("document.querySelectorAll('.w.table tbody td')[2].innerText", "two lines");
    await expectEq("document.querySelectorAll('.w.table tbody tr')[1].getBoundingClientRect().height > 15", true);
    await expectEq("getComputedStyle(document.querySelector('.w.table tbody td')).verticalAlign", "top");
    await expectEq("document.querySelector('.w.table .omitted').textContent", "Not shown: 2 extra cells, 1 line that isn't a row");
  }, wide);
  await test("code in a cell keeps its spaces", "@table()\n@header(`a  b`)\n@end(table)\n\n`a  b`\n\nEnd‸", async () => {
    await expectEq("(() => { const [cell, text] = [...document.querySelectorAll('code.i')].map((c) => c.getBoundingClientRect().width / parseFloat(getComputedStyle(c).fontSize)); return Math.abs(cell - text) < 0.1; })()", true);
  }, "@table()\n@header(`a  b`)\n@end(table)\n\n`a  b`\n\nEnd‸");
  await test("clicking what a table doesn't show goes to the first of it", wide, () => clickIn(".w.table .omitted"), wide.replace("End‸", "End").replace("; 4;", "‸; 4;"));
  const columns = Array.from({ length: 40 }, (_, i) => `column${i}`).join("; ");
  await test("a table wider than the page scrolls in its own box", `@table()\n@header(${columns})\n@end(table)\n\nEnd‸`, async () => {
    await expectEq("(b => b.scrollWidth > b.clientWidth)(document.querySelector('.w.table .scroll'))", true);
    await expectEq("(b => b.scrollWidth <= b.clientWidth)(document.querySelector('.editor').parentElement)", true);
  }, `@table()\n@header(${columns})\n@end(table)\n\nEnd‸`);
  await test("⌘-clicking a link in a table still opens it", "@table()\n@header([x](https://x.org/a))\n@row(1)\n@end(table)\n\nEnd‸", async () => {
    await evaluate("__calls.length = 0");
    await clickIn(".w.table [data-href]", { modifiers: process.platform === "darwin" ? 4 : 2 });
    await expectEq(calls("open_url"), "open_url");
  }, "@table()\n@header([x](https://x.org/a))\n@row(1)\n@end(table)\n\nEnd‸");
  await test("a press on a formula released off it changes nothing", "$drawn$ and text‸", async () => {
    await mouseAt("mousePressed", await pointIn(".w.math"));
    await sleep(30);
    await mouseAt("mouseReleased", await pointIn(".editor .b", { at: (r) => [r.right - 2, r.top + r.height / 2] }));
    await sleep(50);
    await expectEq("document.querySelectorAll('.w.math').length", 1);
  }, "$drawn$ and text‸");
  await test("a plain click on a link in a table puts the caret there", "@table()\n@header([x](https://x.org/a))\n@row(1)\n@end(table)\n\nEnd‸", () => clickIn(".w.table [data-href]", { at: (r) => [r.right - 1, r.top + r.height / 2] }), "@table()\n@header([x](https://x.org/a)‸)\n@row(1)\n@end(table)\n\nEnd");
  await test("⌘-clicking a link opens it, leaving the caret", "See [x](https://x.org/a) now‸", async () => {
    await evaluate("__calls.length = 0");
    await clickIn("[data-href]", { modifiers: cmd });
    await expectEq(calls("open_url"), "open_url");
  }, "See [x](https://x.org/a) now‸");
  await test("⌘-clicking a link to a heading goes to it", "# Plan {#plan}\n\nSee [p](#plan)‸", () => clickIn("[data-href='#plan']", { modifiers: cmd }), "# ‸Plan {#plan}\n\nSee [p](#plan)");
  await test("clicking text beside a formula still goes where it is clicked", "$drawn$ tail\n\nEnd‸", async () => {
    await shown(".w.math");
    await clickIn(".editor .b", { at: (r) => [r.right - 2, r.top + r.height / 2] });
    await expectEq("document.querySelectorAll('.w.math').length", 1);
  }, "$drawn$ tail‸\n\nEnd");

  console.log("tables");
  const T = (header, row, tail = "\n\nEnd") => `@table()\n@header(${header})\n@row(${row})\n@end(table)${tail}`;
  const menu = async (id) => {
    await evaluate(`__listeners["menu"][0]({ payload: ${literal(id)} })`);
    await sleep(30);
  };
  const press = async (...names) => {
    for (const name of names) await key(name);
  };
  const composeIn = async (...steps) => {
    for (const t of steps) {
      await send("Input.imeSetComposition", { text: t, selectionStart: t.length, selectionEnd: t.length });
      await sleep(20);
    }
    await send("Input.insertText", { text: steps.at(-1) });
    await sleep(30);
  };
  const pasteText = (text) => evaluate(`(() => {
    const dt = new DataTransfer();
    dt.setData("text/plain", ${literal(text)});
    document.querySelector(".editor").dispatchEvent(new ClipboardEvent("paste", { clipboardData: dt, bubbles: true, cancelable: true }));
  })()`);
  const drawnTables = "document.querySelectorAll('.w.table.cells').length";
  const cellEnd = (r) => [r.right - 2, r.top + r.height / 2];

  await test("a click in a cell puts the caret where it is clicked, the table still drawn", T("a; b", "120; x") + "‸", async () => {
    await clickIn(".w.table td", { at: cellEnd });
    await type("7");
    await expectEq(drawnTables, 1);
    await expectEq("document.querySelector('.w.table').innerText.includes('@row')", false);
  }, T("a; b", "1207‸; x"));
  await test("a click in an empty cell, and typing there", T("a; b", "1;") + "‸", async () => {
    await clickIn(".w.table td", { i: 1 });
    await type("x");
  }, T("a; b", "1; x‸"));
  await test("typing in a row of empty cells", T("a; b", "‸;"), () => type("hi"), T("a; b", "hi‸;"));
  await test("a cell emptied and typed in again", T("a; b", "1‸; 2"), async () => { await press("Backspace"); await type("9"); }, T("a; b", "9‸; 2"));
  await test("typing inside bold text in a cell", T("a; b", "**b‸**; 2"), () => type("x"), T("a; b", "**bx‸**; 2"));
  await test("a space typed at a cell's end shows, then a word", T("a; b", "one‸; 2"), async () => {
    const width = "(() => { const r = document.createRange(); r.selectNodeContents(document.querySelector('.w.table td')); return r.getBoundingClientRect().width; })()";
    const before = await evaluate(width);
    await type(" ");
    await expectEq(`${width} > ${before} + 2`, true);
    await type("two");
  }, T("a; b", "one two‸; 2"));
  await test("a semicolon typed in a cell is text, and shows without its backslash", T("a; b", "x‸; 2"), async () => {
    await type(";y");
    await expectEq("document.querySelector('.w.table td').innerText", "x;y");
  }, T("a; b", String.raw`x\;y‸; 2`));
  await test("Backspace over a semicolon takes its backslash", T("a; b", "x‸; 2"), async () => { await type(";"); await press("Backspace"); }, T("a; b", "x‸; 2"));
  await test("the arrows take a semicolon and its backslash as one", T("a; b", String.raw`x\;y‸; 2`), async () => {
    await press("ArrowLeft", "ArrowLeft");
    await type("1");
    await press("ArrowRight");
    await type("2");
  }, T("a; b", String.raw`x1\;2‸y; 2`));
  await test("a cell starting with a semicolon is typed in before it", T("a; b", String.raw`‸\;y; 2`), () => type("x"), T("a; b", String.raw`x‸\;y; 2`));
  await test("a formula typed in a cell", T("a; b", "‸; 2"), () => type("$x$"), T("a; b", "$x$‸; 2"));
  await test("undo right after it leaves the dollars as text", T("a; b", "‸; 2"), async () => { await type("$x$"); await menu("undo"); }, T("a; b", String.raw`\$x\$‸; 2`));
  await test("brackets are paired in a cell, and the row's aren't its", T("a; b", "1; x‸"), async () => {
    await type("(y)");
    await type(")");
  }, T("a; b", String.raw`1; x(y)\)‸`));
  await test("Backspace in a row's only, empty cell leaves the row", T("a", "‸"), () => press("Backspace"), T("a", "‸"));
  await test("a word typed in a cell is undone as one", T("a; b", "1; ‸2"), async () => { await type("abc"); await menu("undo"); }, T("a; b", "1; ‸2"));
  await test("going to another cell starts another undo step", T("a; b", "1‸; 2"), async () => {
    await type("x");
    await press("Tab");
    await type("y");
    await menu("undo");
  }, T("a; b", "1x; 2‸"));

  await test("Tab goes to the end of the next cell", T("a; b", "1‸; 23"), () => press("Tab"), T("a; b", "1; 23‸"));
  await test("Tab goes on to the next row", T("a; b‸", "1; 2"), () => press("Tab"), T("a; b", "1‸; 2"));
  await test("⇧Tab goes back, and stays in the first cell", T("a; b", "1‸; 2"), async () => { for (let i = 0; i < 4; i++) await key("Tab", { shift: true }); }, T("a‸; b", "1; 2"));
  await test("Tab passes over joined cells", T("H‸; <; c", "1; 2; 3"), () => press("Tab"), T("H; <; c‸", "1; 2; 3"));
  await test("Enter and ⇧Enter write nothing in a cell", T("a; b", "1‸; 2"), async () => { await key("Enter", { shift: true }); }, T("a; b", "1‸; 2"));
  await test("→ goes on to the start of the next cell", T("a; b", "1‸; 23"), () => press("ArrowRight"), T("a; b", "1; ‸23"));
  await test("→ goes on to the next row", T("a; b‸", "1; 2"), () => press("ArrowRight"), T("a; b", "‸1; 2"));
  await test("← goes back to the end of the one before", T("a; b", "12; ‸3"), () => press("ArrowLeft"), T("a; b", "12‸; 3"));
  await test("→ and ← stop in an empty cell", T("a; b; c", "1‸;; 3"), async () => {
    await press("ArrowRight", "ArrowRight", "ArrowLeft");
    await type("x");
  }, T("a; b; c", "1; x‸; 3"));
  await test("↓ and ↑ go to the cell below and above", T("a; b‸", "1; 2"), async () => {
    await press("ArrowDown");
    await type("x");
    await press("ArrowUp");
    await type("y");
  }, T("a; by‸", "1; 2x"));
  await test("↓ into an empty cell", T("a; b‸", "1;"), async () => { await press("ArrowDown"); await type("x"); }, T("a; b", "1; x‸"));
  await test("↓ from a joined cell goes to the one under the caret", T(`H; ${"wide ".repeat(8)}‸; <`, "1; 2; 3"), () => press("ArrowDown"), T(`H; ${"wide ".repeat(8)}; <`, "1; 2; 3‸"));
  await test("↓ out of the table", T("a", "1‸"), () => press("ArrowDown"), T("a", "1", "\n‸\nEnd"));
  await test("→ out of the table", T("a", "1‸"), () => press("ArrowRight"), T("a", "1", "\n‸\nEnd"));
  await test("↑ and ← out of the table", "Top\n\n" + T("‸a", "1"), async () => {
    await press("ArrowUp");
    await type("x");
    await press("ArrowDown", "ArrowLeft");
    await type("y");
  }, "Top\nxy‸\n" + T("a", "1"));
  await test("↑ and ← into the table from below", T("a", "1", "\n‸\nEnd"), async () => {
    await press("ArrowUp");
    await type("x");
    await press("ArrowDown", "ArrowLeft");
    await type("y");
  }, T("a", "x1y‸"));
  const lines = Array.from({ length: 60 }, (_, i) => `word${i}`).join(" ");
  await test("↓ in a cell of several lines goes down in it", T("a; b", `‸${lines}; 2`), async () => {
    await press("ArrowDown");
    // The page tells of the caret after the key.
    await waitFor("(([a]) => a > 40 && a < 400)(wasmBindings.rinee_selection())");
    await press("ArrowUp");
  }, T("a; b", `‸${lines}; 2`));
  const rows = (n, mark) => {
    const each = Array.from({ length: n }, (_, i) => `@row(${i}; x${mark === i ? "‸" : ""})`);
    return `@table()\n@header(a; b)\n${each.join("\n")}\n@end(table)\n\nEnd`;
  };
  await test("↓ goes on past what is in view", rows(80, 0), async () => {
    for (let i = 0; i < 70; i++) await press("ArrowDown");
    await inView("getSelection().getRangeAt(0)");
  }, rows(80, 70));
  await test("↑ goes back up past what is in view", rows(80, 75), async () => {
    for (let i = 0; i < 70; i++) await press("ArrowUp");
    await inView("getSelection().getRangeAt(0)");
  }, rows(80, 5));
  await test("a table alone in the document is left by ↓", T("a", "1‸", ""), async () => { await press("ArrowDown"); await type("x"); }, T("a", "1", "\nx‸"));
  await test("a table alone in the document is left by ↑", T("a‸", "1", ""), async () => { await press("ArrowUp"); await type("x"); }, "x‸\n" + T("a", "1", ""));
  await test("a document starting with a table opens drawn, in its first cell", "x‸", async () => {
    await evaluate(`wasmBindings.rinee_load(${literal(T("a", "1"))})`);
    await expectEq(drawnTables, 1);
  }, T("‸a", "1"));

  await test("Backspace at a cell's start and Delete at its end change nothing", T("a; b", "1; ‸2"), async () => { await press("Backspace", "ArrowRight", "Delete"); }, T("a; b", "1; 2‸"));
  await test("⌥⌫ at a cell's start changes nothing", T("a; b", "one; ‸two"), () => key("Backspace", { alt: true, commands: ["deleteWordBackward"] }), T("a; b", "one; ‸two"));
  await test("⌥⌫ in a cell deletes a word of it", T("a; b", "one; two three‸"), () => key("Backspace", { alt: true, commands: ["deleteWordBackward"] }), T("a; b", "one; two ‸"));
  await test("⌘⌫ deletes to the cell's start", T("a; b", "one; two three‸"), () => key("Backspace", { cmd: true, commands: ["deleteToBeginningOfLine"] }), T("a; b", "one;‸ "));

  await test("Vietnamese composed in a cell", T("a; b", "Ti‸; 2"), () => composeIn("ê", "ên", "ếng"), T("a; b", "Tiếng‸; 2"));
  await test("Japanese composed in an empty cell, then in the next", T("a; b; c", "1‸;;"), async () => {
    await press("Tab");
    await composeIn("に", "日本");
    await press("Tab");
    await composeIn("ご", "語");
    await type("x");
  }, T("a; b; c", "1; 日本; 語x‸"));

  await test("bold on a word of a cell", T("a; b", "one ‸two‸; 2"), () => menu("bold"), T("a; b", "one **‸two‸**; 2"));
  await test("a heading or list command does nothing in a cell", T("a; b", "1‸; 2"), async () => {
    for (const id of ["heading_2", "heading_up", "bullet_list", "quote", "move_line_up"]) await menu(id);
  }, T("a; b", "1‸; 2"));
  await test("text pasted in a cell stays in it", T("a; b", "1‸; 2"), () => pasteText("a;b\n(c"), T("a; b", String.raw`1a\;b \(c‸; 2`));
  await test("a block inserted from a cell goes after the table", T("a; b", "1‸; 2"), () => menu("insert:math"), T("a; b", "1; 2", "\n\n@math()\n‸\n@end(math)\n\nEnd"));
  await test("a suggestion takes Enter before the table does", "# Intro {#sec-intro}\n\n" + T("a; b", "‸; 2"), async () => {
    await type("@ref(s");
    await shown(".completion");
    await press("Enter");
  }, "# Intro {#sec-intro}\n\n" + T("a; b", "@ref(sec-intro‸); 2"));
  await test("a double click selects a word of a cell", T("a; b", "one two; 2") + "‸", async () => {
    const at = (r) => [r.left + 20, r.top + r.height / 2];
    await clickIn(".w.table td", { at });
    await clickIn(".w.table td", { at, clickCount: 2 });
  }, T("a; b", "‸one‸ two; 2"));
  await test("a triple click selects a cell's text", T("a; b", "one two; 2") + "‸", async () => {
    for (const clickCount of [1, 2, 3]) await clickIn(".w.table td", { clickCount });
  }, T("a; b", "‸one two‸; 2"));
  await test("a formula in a cell is edited where it is clicked", T("a; b", "$drawn$; 2") + "‸", async () => {
    await clickIn(".w.table .w.math");
    await expectEq(drawnTables, 1);
  }, T("a; b", "$drawn‸$; 2"));
  await test("a click on a cell its row lacks shows the source, where it goes", T("a; b; c", "1") + "‸", async () => {
    await clickIn(".w.table td", { i: 2 });
    await expectEq(drawnTables, 0);
  }, T("a; b; c", "1‸"));
  await test("a click on a table's caption shows its source, there", `@table(caption="Cap")\n@header(a)\n@end(table)\n\nEnd‸`, async () => {
    await clickIn(".w.table .caption");
    await expectEq(drawnTables, 0);
    await type("s");
  }, `@table(caption="Caps‸")\n@header(a)\n@end(table)\n\nEnd`);
  await test("text dropped in a cell stays in it", "One; two\n\n" + T("a; b", "1; 2") + "‸", async () => {
    const [x, y] = await pointIn(".w.table td", { at: cellEnd });
    await evaluate(`(() => {
      const dt = new DataTransfer();
      dt.setData("text/plain", "a;b");
      document.querySelector(".editor").dispatchEvent(new DragEvent("drop", { dataTransfer: dt, clientX: ${x}, clientY: ${y}, bubbles: true, cancelable: true }));
    })()`);
  }, "One; two\n\n" + T("a; b", String.raw`1 ‸a\;b‸; 2`));
  await test("a line break in a cell's source shows as a space, and is deleted as one", "@table()\n@header(one\n  ‸two)\n@end(table)", async () => {
    await expectEq("document.querySelector('.w.table th').innerText", "one two");
    await press("Backspace");
  }, "@table()\n@header(one‸two)\n@end(table)");
  const called = (row) => "@callout(note)\n" + T("a; b", row, "") + "\n@end(callout)";
  await test("a table in a callout is typed in", called("‸; 2"), () => type("x;"), called(String.raw`x\;‸; 2`));
  await test("a selection from the text above into a table takes all of it", "T‸op\n\n" + T("a; b", "1; 2"), async () => {
    const p = await pointIn(".w.table td", { at: cellEnd });
    await mouseAt("mousePressed", p, { modifiers: 8 });
    await mouseAt("mouseReleased", p, { modifiers: 8 });
    await sleep(50);
  }, "T‸op\n\n" + T("a; b", "1; 2", "") + "‸\n\nEnd");
  await test("a wide table is scrolled to the caret's cell", `@table()\n@header(${columns}‸)\n@end(table)`, async () => {
    const scrolled = "document.querySelector('.w.table .scroll').scrollLeft";
    await key("Tab", { shift: true });
    await expectEq(`${scrolled} > 100`, true);
    for (let i = 0; i < 38; i++) await key("Tab", { shift: true });
    await expectEq(`${scrolled} < 50`, true);
  }, `@table()\n@header(${columns.replace("column0", "column0‸")})\n@end(table)`);

  // Once a key's selection change has come.
  const sourceShows = async (yes) => {
    await waitFor(`${drawnTables} === ${yes ? 0 : 1}`);
    await expectEq(drawnTables, yes ? 0 : 1);
  };
  await test("Edit Source keeps the caret at its character, and back", T("a; b", "12‸3; 4"), async () => {
    await menu("table:source");
    await sourceShows(true);
    await expectEq("document.querySelector('.b.table .src').textContent.includes('@row(123; 4)')", true);
    await type("x");
    await menu("table:source");
    await sourceShows(false);
    await type("y");
  }, T("a; b", "12xy‸3; 4"));
  await test("a table's source is edited as text", T("a; b", "1; 2‸"), async () => {
    await menu("table:source");
    await press("ArrowRight", "Enter");
    await type("@row(3; 4)");
    await sourceShows(true);
  }, "@table()\n@header(a; b)\n@row(1; 2)\n@row(3; 4)‸\n@end(table)\n\nEnd");
  await test("a table's source is drawn once the caret leaves it", T("a; b", "1; 2‸"), async () => {
    await menu("table:source");
    await press("ArrowDown", "ArrowDown");
    await sourceShows(false);
  }, T("a; b", "1; 2", "\n‸\nEnd"));
  await test("Edit Source from outside a cell of the source goes to the nearest", T("a; b", "1; 2‸"), async () => {
    await menu("table:source");
    await press("ArrowDown");
    await menu("table:source");
    await sourceShows(false);
  }, T("a; b", "1; 2‸"));
  await test("Edit Source outside a table says so", "Text‸", async () => {
    await menu("table:source");
    await expectEq("document.querySelector('.status').textContent.includes('Put the caret in a table.')", true);
  }, "Text‸");
  await test("a find match outside a table's cells shows its source, one in a cell doesn't", `@table(align=[left])\n@header(wood)\n@end(table)\n\nEnd‸`, async () => {
    await menu("find");
    await sleep(30);
    await type("wood");
    await sleep(30);
    await sourceShows(false);
    for (let i = 0; i < 4; i++) await key("Backspace");
    await type("align");
    await sleep(30);
    await sourceShows(true);
    await key("Escape");
  }, `@table(‸align‸=[left])\n@header(wood)\n@end(table)\n\nEnd`);
  await test("a table typed by hand shows its source until the caret leaves it", "Top\n\n‸\n\nEnd", async () => {
    for (const ch of "@table()\n@header(a; <; b)\n@row(1; $x; 3)\n@row(4;; 5)\n@end(table)") {
      await type(ch);
      await expectEq(drawnTables, 0);
    }
    await press("ArrowDown");
    await sourceShows(false);
  }, "Top\n\n@table()\n@header(a; <; b)\n@row(1; $x; 3)\n@row(4;; 5)\n@end(table)\n‸\nEnd");
  await test("Insert › Table is drawn at once, its first header selected", "Top‸", async () => {
    await menu("insert:table");
    await sourceShows(false);
    await type("x");
  }, "Top\n\n@table()\n@header(x‸; Column)\n@row(Cell; Cell)\n@end(table)");

  console.log("selecting a table's cells");
  const cellsAre = async (want) => {
    const cells = "Array.from(wasmBindings.rinee_cells()).join()";
    await waitFor(`${cells} === "${want}"`);
    await expectEq(cells, want);
  };
  // Two header cells, joined over the second and third column, and two rows.
  const M = (cells) => `@table()\n@header(a; b; <)\n${cells}\n@end(table)\n\nEnd`;
  const nine = "@row(1; 2; 3)\n@row(4; 5; 6)";
  const selectAll = () => key("a", { cmd: true, commands: ["selectAll"] });
  // A real drag, its button held, over the middles of the cells `is`.
  const dragOver = async (...is) => {
    const points = [];
    for (const i of is) points.push(typeof i === "number" ? await pointIn(".w.table :is(td, th)", { i }) : i);
    await mouseAt("mousePressed", points[0]);
    // A hand moves a little first: Chrome starts a selection at the first move.
    points.splice(1, 0, [points[0][0] + 1, points[0][1]]);
    for (const [x, y] of points.slice(1)) {
      await send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y, button: "left", buttons: 1 });
      await sleep(20);
    }
    await mouseAt("mouseReleased", points.at(-1));
    await sleep(50);
  };
  await test("the first letter composed on a selected cell replaces its text", T("a; b", "old‸; 2"), async () => {
    await press("Enter");
    await cellsAre("1,0,1,0");
    await composeIn("に", "日本");
    await cellsAre("");
  }, T("a; b", "日本‸; 2"));
  await test("a composition on a selected cell given up leaves its text", T("a; b", "old‸; 2"), async () => {
    await press("Enter");
    await send("Input.imeSetComposition", { text: "に", selectionStart: 1, selectionEnd: 1 });
    await sleep(20);
    await send("Input.imeSetComposition", { text: "", selectionStart: 0, selectionEnd: 0 });
    await sleep(50);
    await expectEq("document.querySelector('.w.table td').innerText", "old");
  }, T("a; b", "old‸; 2"));
  await test("composing on a selected empty cell", T("a; b", "‸; 2"), async () => { await press("Enter"); await composeIn("ê", "ế"); }, T("a; b", "ế‸; 2"));
  await test("Enter selects the cell, and again edits it at its end", T("a; b", "o‸ne; 2"), async () => {
    await press("Enter");
    await cellsAre("1,0,1,0");
    await expectEq("document.querySelectorAll('[aria-selected=true]').length", 1);
    await press("Enter");
    await cellsAre("");
    await expectEq("document.querySelectorAll('[aria-selected=true]').length", 0);
    await type("x");
  }, T("a; b", "onex‸; 2"));
  await test("⇧Enter does nothing to a cell selected", T("a; b", "1‸; 2"), async () => { await press("Enter"); await key("Enter", { shift: true }); await cellsAre("1,0,1,0"); }, T("a; b", "1‸; 2"));
  await test("typing replaces what a selected cell holds, as one undo step", T("a; b", "one; **t‸wo**"), async () => {
    await press("Enter");
    await type("xy;");
    await expectEq("wasmBindings.rinee_text().includes('xy')", true);
    await menu("undo");
  }, T("a; b", "one; **two**‸"));
  await test("after undoing it, the cell is selected again", T("a; b", "one‸; 2"), async () => { await press("Enter"); await type("x"); await menu("undo"); await cellsAre("1,0,1,0"); }, T("a; b", "one‸; 2"));
  await test("Tab and ⇧Tab select the next cell and the one before", M(nine).replace("a;", "a‸;"), async () => {
    await press("Enter", "Tab");
    await cellsAre("0,1,0,1");
    await press("Tab");
    await cellsAre("1,0,1,0");
    await key("Tab", { shift: true });
    await cellsAre("0,1,0,1");
  }, M(nine).replace("b;", "b‸;"));
  await test("the arrows select another cell, and with ⇧ extend", M(nine).replace("2;", "2‸;"), async () => {
    await press("Enter", "ArrowRight");
    await cellsAre("1,2,1,2");
    await press("ArrowDown", "ArrowDown", "ArrowRight");
    await cellsAre("2,2,2,2");
    await key("ArrowLeft", { shift: true });
    await cellsAre("2,2,2,1");
    await key("ArrowUp", { shift: true });
    await cellsAre("2,2,1,1");
    await expectEq("document.querySelectorAll('[aria-selected=true]').length", 4);
    await press("ArrowLeft");
    await cellsAre("2,1,2,1");
    await press("ArrowUp", "ArrowUp", "ArrowUp");
    await cellsAre("0,1,0,1");
  }, M(nine).replace("b;", "b‸;"));
  await test("⇧ and an arrow over a cell's edge selects cells", T("a; b", "1‸; 2"), async () => { await key("ArrowRight", { shift: true }); await cellsAre("1,0,1,1"); }, T("a; b", "1‸; 2"));
  await test("⇧ and an arrow within a cell selects text", T("a; b", "one‸; 2"), async () => { await key("ArrowLeft", { shift: true }); await cellsAre(""); }, T("a; b", "on‸e‸; 2"));
  await test("Backspace clears the cells selected, and undo gives them back", M(nine).replace("5;", "5‸;"), async () => {
    await press("Enter");
    await key("ArrowRight", { shift: true });
    await key("ArrowUp", { shift: true });
    await press("Backspace");
    await expectEq(String.raw`wasmBindings.rinee_text().includes('@row(1; ; )\n@row(4; ; )')`, true);
    await cellsAre("2,1,1,2");
    await menu("undo");
    await cellsAre("2,1,1,2");
  }, M(nine).replace("5;", "5‸;"));
  await test("Esc selects the cell, then leaves the table", T("a; b", "1‸; 2"), async () => {
    await press("Escape");
    await cellsAre("1,0,1,0");
    await press("Escape");
    await cellsAre("");
  }, T("a; b", "1; 2", "\n‸\nEnd"));
  await test("Tab in the last cell adds a row", T("a; b", "1; 2‸"), async () => { await press("Tab"); await type("x"); }, T("a; b", "1; 2)\n@row(x‸; "));
  await test("Tab in the last cell selected adds a row, its first cell selected", T("a; b", "1; 2‸"), async () => { await press("Enter", "Tab"); await cellsAre("2,0,2,0"); }, T("a; b", "1; 2)\n@row(‸; "));
  await test("a drag from a cell to others selects them, the first the active one", M(nine) + "‸", async () => {
    await dragOver(3, 7, 6);
    await cellsAre("1,1,2,1");
    await expectEq("document.querySelectorAll('[aria-selected=true]').length", 2);
  }, M(nine).replace("2;", "2‸;"));
  await test("a drag over a joined cell takes in all of it", M(nine) + "‸", async () => {
    await dragOver(3, 1);
    await cellsAre("1,1,0,1");
    await expectEq("document.querySelectorAll('[aria-selected=true]').length", 3);
  }, M(nine).replace("2;", "2‸;"));
  await test("a drag back to its cell selects text", T("a; b", "one two; 2") + "‸", async () => {
    const [x, y] = await pointIn(".w.table td", { at: (r) => [r.left + 4, r.top + r.height / 2] });
    await dragOver([x, y], 3, await pointIn(".w.table td", { at: cellEnd }));
    await cellsAre("");
  }, T("a; b", "‸one two‸; 2"));
  await test("a drag from a cell to the text below takes in the table", T("a; b", "1; 2") + "‸", async () => {
    await dragOver(2, 3, await pointIn(".editor .b:last-child", { at: (r) => [r.left + 2, r.top + r.height / 2] }));
    await cellsAre("");
  }, "‸" + T("a; b", "1; 2") .replace("End", "‸End"));
  await test("a drag from a formula in a cell selects cells too", T("a; b", "$drawn$; 2") + "‸", async () => {
    await dragOver(await pointIn(".w.table .w.math"), 3);
    await cellsAre("1,0,1,1");
  }, T("a; b", "$drawn$‸; 2"));
  await test("a formula in a cell pressed and released outside the table changes nothing", T("a; b", "$drawn$; 2") + "‸", async () => {
    await dragOver(await pointIn(".w.table .w.math"), await pointIn(".editor .b:last-child"));
  }, T("a; b", "$drawn$; 2") + "‸");
  await test("⇧-click selects the cells up to it", M(nine).replace("1;", "1‸;"), async () => {
    await clickIn(".w.table :is(td, th)", { i: 6, modifiers: 8 });
    await cellsAre("1,0,2,1");
    await clickIn(".w.table :is(td, th)", { i: 4, modifiers: 8 });
    await cellsAre("1,0,1,2");
  }, M(nine).replace("1;", "1‸;"));
  await test("a click on a selected cell edits it", T("a; b", "‸; 2"), async () => {
    await press("Enter");
    await clickIn(".w.table td");
    await cellsAre("");
  }, T("a; b", "‸; 2"));
  await test("⌘A takes the cell's text, the table's cells, then the document", "Top\n\n" + T("a; b", "o‸ne; 2"), async () => {
    await selectAll();
    await expectEq("(([a, b]) => b - a)(wasmBindings.rinee_selection())", 3);
    await selectAll();
    await cellsAre("0,0,1,1");
    await selectAll();
    await cellsAre("");
  }, "‸Top\n\n" + T("a; b", "one; 2") + "‸");
  await test("⌘L selects the caret's row", T("a; b", "1; 2‸"), async () => { await menu("select_line"); await cellsAre("1,0,1,1"); }, T("a; b", "1‸; 2"));
  await test("format, heading and list commands do nothing to cells selected", T("a; b", "1‸; 2"), async () => {
    await press("Enter");
    for (const id of ["bold", "link", "clear_formatting", "insert_footnote", "heading_1", "quote", "move_line_down"]) await menu(id);
    await cellsAre("1,0,1,0");
  }, T("a; b", "1‸; 2"));
  await test("the caret and the page's own selection don't show with cells selected", T("a; b", "one‸; 2"), async () => {
    await press("Enter");
    await expectEq("getComputedStyle(document.querySelector('.editor')).caretColor", "rgba(0, 0, 0, 0)");
    await expectEq("getComputedStyle(document.querySelector('.editor'), '::selection').backgroundColor", "rgba(0, 0, 0, 0)");
  }, T("a; b", "one‸; 2"));
  await test("a cell selected doesn't show its markup", T("a; b", "**o‸ne**; 2"), async () => {
    await press("Enter");
    await expectEq("document.querySelector('.w.table td').innerText", "one");
  }, T("a; b", "**one**‸; 2"));
  await test("an arrow brings the cell it selects into view", rows(80, 0), async () => {
    await press("Enter");
    for (let i = 0; i < 60; i++) await press("ArrowDown");
    await inView("document.querySelector('[aria-selected=true]')");
  }, rows(80, 60));

  console.log("copying a table's cells");
  // What `type` (`copy`, `cut`) puts on the clipboard, as "text / html".
  const clip = (type) => evaluate(`(() => {
    const dt = new DataTransfer();
    document.querySelector(".editor").dispatchEvent(new ClipboardEvent("${type}", { clipboardData: dt, bubbles: true, cancelable: true }));
    return dt.getData("text/plain") + " / " + dt.getData("text/html");
  })()`);
  const same = (got, want) => {
    if (got !== want) throw new Error(`${JSON.stringify(got)}, expected ${JSON.stringify(want)}`);
  };
  await test("selecting cells closes the suggestions for the text typed", T("‸; b", "1; 2"), async () => {
    await type(":tad");
    await waitFor("document.querySelectorAll('.completion').length === 1");
    await menu("table:select_table");
    await expectEq("document.querySelectorAll('.completion').length", 0);
    await press("Tab");
    await cellsAre("0,1,0,1");
    await press("Enter");
  }, T(":tad; b‸", "1; 2"));
  if (process.platform === "darwin") {
    await test("the Mac's ⌃Y replaces the text of the cell selected", T("a; b", "‸1; 2"), async () => {
      await key("k", { ctrl: true });
      await press("Tab", "Enter");
      await key("y", { ctrl: true });
    }, T("a; b", "; 1‸"));
  }
  await test("cells are copied as tabs and as a table", T("a; b", String.raw`‸1\;; **2**`), async () => {
    await press("Enter");
    await key("ArrowRight", { shift: true });
    same(await clip("copy"), "1;\t2 / <table><tr><td>1;</td><td><b>2</b></td></tr></table>");
    await cellsAre("1,0,1,1");
  }, T("a; b", String.raw`1\;‸; **2**`));
  await test("cells cut are cleared, in one undo step", T("a; b", "1‸; 2"), async () => {
    await press("Enter");
    await key("ArrowRight", { shift: true });
    same((await clip("cut")).split(" / ")[0], "1\t2");
    await expectEq("wasmBindings.rinee_text().includes('@row(; )')", true);
    await menu("undo");
    await cellsAre("1,0,1,1");
  }, T("a; b", "1‸; 2"));
  await test("a cell's text is copied without its backslashes", T("a; b", String.raw`‸1\;x‸; 2`), async () => same(await clip("copy"), "1;x / "), T("a; b", String.raw`‸1\;x‸; 2`));
  await test("a cell's text cut leaves the cell", T("a; b", String.raw`1‸\;x‸; 2`), async () => same(await clip("cut"), ";x / "), T("a; b", "1‸; 2"));
  await test("text from a spreadsheet is pasted in a cell on one line", T("a; b", "‸; 2"), () => pasteText("a\tb\r\nc;d\r\n"), T("a; b", String.raw`a b c\;d‸; 2`));
  await test("a paste with cells selected replaces the active one's text", T("a; b", "1‸; 2"), async () => {
    await press("Enter");
    await key("ArrowRight", { shift: true });
    await pasteText("x;y");
  }, T("a; b", String.raw`x\;y‸; 2`));
  await test("a table selected with text round it is copied as its source", "T‸op\n\n" + T("a", "1") + "‸", async () => same(await clip("copy"), "op\n\n" + T("a", "1") + " / "), "T‸op\n\n" + T("a", "1") + "‸");

  await test("text pasted over a word it holds is one line", T("a; b", "‸Total‸; 2"), () => pasteText("Total\t5\r\n"), T("a; b", "Total 5‸; 2"));
  await test("⌘E in an empty cell makes code of what is typed", T("a; b", "‸; 2"), async () => {
    await menu("code");
    await expectEq(String.raw`document.querySelector('.w.table').textContent.includes('\\')`, false);
    await type("x;y");
  }, T("a; b", "`x;y‸`; 2"));
  await test("⌘E twice in an empty cell leaves it empty", T("a; b", "‸; 2"), async () => {
    await menu("code");
    await menu("code");
  }, T("a; b", "‸; 2"));
  await test("composing on a cell its row lacks changes nothing", T("a; b", "1‸"), async () => {
    await key("Enter");
    await key("ArrowRight");
    await cellsAre("1,1,1,1");
    await composeIn("に", "日本");
  }, T("a; b", "1‸"));

  console.log("a table's menu");
  const said = async (text) => {
    // Announced too, as a status.
    await waitFor(`document.querySelector(".status-msg[role=status]")?.textContent === ${literal(text)}`);
    await expectEq(`document.querySelector(".status-msg")?.textContent`, text);
  };
  const EDGE = "It is at the edge already.";
  // Each action with the caret in the first row, and what it says.
  await test("cutting cells of a table with errors says why they stay", T("a; b", "1‸; 2; 3"), async () => {
    await key("Enter");
    same((await clip("cut")).split(" / ")[0], "1");
    await said("Fix the table's errors first: Edit Source shows them.");
  }, T("a; b", "1‸; 2; 3"));
  for (const [id, after, says] of [
    ["row_above", "@header(a; b; <)\n@row(; ; )\n@row(1‸; 2; 3)\n@row(4; 5; 6)", "Row inserted."],
    ["row_below", "@header(a; b; <)\n@row(1‸; 2; 3)\n@row(; ; )\n@row(4; 5; 6)", "Row inserted."],
    ["column_before", "@header(; a; b; <)\n@row(; 1‸; 2; 3)\n@row(; 4; 5; 6)", "Column inserted."],
    ["column_after", "@header(a; ; b; <)\n@row(1‸; ; 2; 3)\n@row(4; ; 5; 6)", "Column inserted."],
    ["delete_rows", "@header(a; b; <)\n@row(4‸; 5; 6)", "Rows deleted."],
    ["delete_columns", "@header(b; <)\n@row(2‸; 3)\n@row(5; 6)", "Columns deleted."],
    ["row_up", "@header(a; b; <)\n@row(1‸; 2; 3)\n@row(4; 5; 6)", EDGE],
    ["row_down", "@header(a; b; <)\n@row(4; 5; 6)\n@row(1‸; 2; 3)", "Rows moved."],
    ["column_left", "@header(a; b; <)\n@row(1‸; 2; 3)\n@row(4; 5; 6)", EDGE],
    ["column_right", "@header(b; <; a)\n@row(2; 3; 1‸)\n@row(5; 6; 4)", "Columns moved."],
    ["merge", "@header(a; b; <)\n@row(1‸; 2; 3)\n@row(4; 5; 6)", "Select more than one cell to merge."],
    ["split", "@header(a; b; <)\n@row(1‸; 2; 3)\n@row(4; 5; 6)", "This cell isn't merged."],
  ]) {
    const start = "@header(a; b; <)\n@row(1‸; 2; 3)\n@row(4; 5; 6)";
    const table = (rows) => `@table()\n${rows}\n@end(table)\n\nEnd`;
    await test(`table menu: ${id}`, table(start), async () => {
      await menu(`table:${id}`);
      await said(says);
    }, table(after));
    if (after === start) continue;
    await test(`table menu: ${id}, undone in one step`, table(start), async () => {
      const before = await evaluate("wasmBindings.rinee_text()");
      await menu(`table:${id}`);
      await expectEq(`wasmBindings.rinee_text() !== ${literal(before)}`, true);
      await menu("undo");
    }, table(start));
  }
  for (const [id, words] of [["align_center", "center, left"], ["align_right", "right, left"]]) {
    await test(`table menu: ${id}`, T("a; b", "1‸; 2"), async () => {
      await menu(`table:${id}`);
      await said("Columns aligned.");
    }, T("a; b", "1‸; 2").replace("@table()", `@table(align=[${words}])`));
  }
  await test("table menu: align_left", T("a; b", "1‸; 2").replace("@table()", "@table(align=[right, left])"), () => menu("table:align_left"), T("a; b", "1‸; 2"));
  await test("table menu: merge, then split", M("@row(1‸; 2; 3)"), async () => {
    await press("Enter");
    await key("ArrowRight", { shift: true });
    await menu("table:merge");
    await said("Cells merged.");
    await expectEq("wasmBindings.rinee_text().includes('@row(1 2; <; 3)')", true);
    await menu("table:split");
    await said("Cells split.");
  }, M("@row(1 2‸; ; 3)"));
  await test("cells merged from the last to the first are typed in", T("a; b", "1; 2‸"), async () => {
    await press("Enter");
    await key("ArrowLeft", { shift: true });
    await menu("table:merge");
    await cellsAre("1,0,1,0");
    await type("x");
    await sourceShows(false);
    await type("y");
  }, T("a; b", "xy‸; <"));
  await test("cells merged from the last to the first are pasted over, and Enter goes in", T("a; b", "1; 2‸"), async () => {
    await press("Enter");
    await key("ArrowLeft", { shift: true });
    await menu("table:merge");
    await pasteText("p");
    await press("Enter", "Enter");
    await sourceShows(false);
    await type("q");
  }, T("a; b", "pq‸; <"));
  await test("table menu: delete_table", "Top\n\n" + T("a; b", "1‸; 2"), async () => {
    await menu("table:delete_table");
    await said("Table deleted.");
  }, "Top\n\n‸\n\nEnd");
  for (const [id, cells] of [["select_row", "1,0,1,2"], ["select_column", "0,0,2,0"], ["select_table", "0,0,2,2"]]) {
    await test(`table menu: ${id}`, M(nine.replace("1;", "1‸;")), async () => {
      await menu(`table:${id}`);
      await cellsAre(cells);
      await expectEq("document.activeElement.className.includes('editor')", true);
      await press("Enter");
    }, M(id === "select_row" ? nine.replace("1;", "1‸;") : nine).replace("(a;", id === "select_row" ? "(a;" : "(a‸;"));
  }
  await test("Select Row draws a table whose source is open", M(nine.replace("4", "4‸")), async () => {
    await menu("table:source");
    await sourceShows(true);
    await menu("table:select_row");
    await sourceShows(false);
    await cellsAre("2,0,2,2");
  }, M(nine.replace("4", "4‸")));
  await test("a table's action out of a table says so", "a‸b", async () => {
    await menu("table:row_below");
    await said("Put the caret in a table.");
    await menu("table:select_row");
  }, "a‸b");
  // In the app those keys are the menu's.
  await test("Move Line Down and Up, ⌥↓ and ⌥↑, move a table's rows", M(nine.replace("1;", "1‸;")), async () => {
    await menu("move_line_down");
    await said("Rows moved.");
    await menu("move_line_down");
    await said(EDGE);
    await expectEq(String.raw`wasmBindings.rinee_text().includes('@row(4; 5; 6)\n@row(1; 2; 3)')`, true);
    await menu("move_line_up");
  }, M(nine.replace("1;", "1‸;")));
  await test("⌥→ and ⌥← move the columns of the cells selected", M(nine.replace("1;", "1‸;")), async () => {
    await press("Enter");
    await key("ArrowRight", { alt: true });
    await cellsAre("1,2,1,2");
    await expectEq("wasmBindings.rinee_text().includes('@row(2; 3; 1)')", true);
    await key("ArrowRight", { alt: true });
    await said(EDGE);
    await key("ArrowLeft", { alt: true });
    await cellsAre("1,0,1,0");
  }, M(nine.replace("1;", "1‸;")));
  await test("Backspace over a table's errors says why it can't", M("@row(1‸; 2; 3; 4)"), async () => {
    await press("Enter", "Backspace");
    await said("Fix the table's errors first: Edit Source shows them.");
  }, M("@row(1‸; 2; 3; 4)"));
  // What a right click at a point asks the app to show for a table: the
  // actions that apply, or null for none of a table's.
  const menuAt = async ([x, y]) => {
    await evaluate("delete __args.editor_menu");
    await send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "right", buttons: 2, clickCount: 1 });
    await sleep(30);
    await send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "right", buttons: 0, clickCount: 1 });
    await waitFor("__args.editor_menu");
    return evaluate("(t => t.length ? t.filter(i => i[1]).map(i => i[0]).join(' ') : null)(__args.editor_menu.table)");
  };
  const cellAt = (slot) => pointIn(`.w.table [data-cell="${slot}"]`, { at: (r) => [r.left + r.width / 2, r.top + r.height / 2] });
  await test("a right click in a cell puts the caret there and lists what applies", M(nine) + "‸", async () => {
    same(await menuAt(await cellAt("1,0")), "source row_above row_below column_before column_after delete_rows delete_columns row_down column_right align_left align_center align_right select_row select_column select_table delete_table");
    await expectEq("(s => s >= wasmBindings.rinee_text().indexOf('1;') && s <= wasmBindings.rinee_text().indexOf(';', wasmBindings.rinee_text().indexOf('1;')))(wasmBindings.rinee_selection()[0])", true);
    await menu("table:select_row");
    await press("Enter");
  }, M(nine.replace("1;", "1‸;")));
  await test("a right click on a cell selected keeps the cells", M(nine.replace("1;", "1‸;")), async () => {
    await press("Enter");
    await key("ArrowRight", { shift: true });
    same((await menuAt(await cellAt("1,1"))).includes(" merge "), true);
    await cellsAre("1,0,1,1");
    await menu("table:merge");
  }, M(nine.replace("1; 2", "1 2‸; <")));
  await test("a right click on a cell not selected drops the cells", M(nine.replace("1;", "1‸;")), async () => {
    await press("Enter");
    await key("ArrowRight", { shift: true });
    same((await menuAt(await cellAt("2,2"))).includes("merge"), false);
    await cellsAre("");
    await press("End");
  }, M(nine.replace("6", "6‸")));
  await test("a right click off a table lists none of its actions", M(nine.replace("1;", "1‸;")), async () => {
    same(await menuAt(await pointIn(".editor .b:last-child", { at: (r) => [r.left + 6, r.top + r.height / 2] })), null);
    await press("End");
  }, M(nine) + "‸");

  console.log("the controls over a table");
  const button = (label) => `.table-controls button[aria-label="${label}"]`;
  const showing = `[...document.querySelectorAll(".table-controls button")].filter(b => b.offsetWidth).map(b => b.ariaLabel).join()`;
  const shows = async (...labels) => {
    await waitFor(`${showing} === ${literal(labels.join())}`);
    await expectEq(showing, labels.join());
  };
  const mid = (selector) => pointIn(selector, { at: (r) => [r.left + r.width / 2, r.top + r.height / 2] });
  const hover = async (point) => {
    await mouseAt("mouseMoved", point, { button: "none", buttons: 0 });
    await sleep(50);
  };
  const clickOn = async (label, modifiers = {}) => {
    await waitFor(`document.querySelector(${literal(button(label))})?.offsetWidth`);
    await clickIn(button(label), { at: (r) => [r.left + r.width / 2, r.top + r.height / 2], ...modifiers });
    await sleep(50);
  };
  const all = (row, column) => [`Select row ${row}`, `Select column ${column}`, "Add a row", "Add a column", "Edit Source"];
  // The rows moved with the pointer: from a handle to a point, not released.
  const lift = async (label, to) => {
    await waitFor(`document.querySelector(${literal(button(label))})?.offsetWidth`);
    const from = await mid(button(label));
    await mouseAt("mousePressed", from);
    await mouseAt("mouseMoved", [from[0] + 6, from[1] + 6], { buttons: 1 });
    await mouseAt("mouseMoved", to, { buttons: 1 });
    await sleep(50);
    return to;
  };
  const edgeOf = (slot, where) => pointIn(`.w.table [data-cell="${slot}"]`, { at: where });
  const top = (r) => [r.left + 5, r.top + 2];
  const bottom = (r) => [r.left + 5, r.bottom - 2];
  await test("the controls are the pointer's cell's, else the caret's", M(nine.replace("1;", "1‸;")), async () => {
    await hover(await mid(".editor .b:last-child"));
    await shows(...all(2, 1));
    await hover(await cellAt("2,2"));
    await shows(...all(3, 3));
    await hover(await mid(".editor .b:last-child"));
    await shows(...all(2, 1));
  }, M(nine.replace("1;", "1‸;")));
  await test("no controls show off a table", M(nine) + "‸", async () => {
    await hover(await cellAt("1,0"));
    await shows(...all(2, 1));
    await hover(await mid(".editor .b:last-child"));
    await shows();
  }, M(nine) + "‸");
  await test("the controls stay as the pointer goes to one, and along them", M(nine) + "‸", async () => {
    await hover(await cellAt("1,0"));
    await hover(await mid(button("Select row 2")));
    await expectEq(`${showing}.includes("Select row 2")`, true);
    const [x] = await mid(button("Select row 2"));
    await hover([x, (await cellAt("2,0"))[1]]);
    await expectEq(`${showing}.includes("Select row 3")`, true);
  }, M(nine) + "‸");
  await test("no controls over a table open as source", M(nine.replace("1;", "1‸;")), async () => {
    await menu("table:source");
    await hover(await mid(".editor .b:last-child"));
    await shows();
  }, M(nine.replace("1;", "1‸;")));
  await test("a column's handle leaves the caption over it to be clicked", '@table(caption="Memory")\n@header(a)\n@row(1)\n@end(table)\n\nEnd‸', async () => {
    await hover(await cellAt("1,0"));
    await shows(...all(2, 1));
    const under = "(r => document.elementFromPoint(r.left + r.width / 2, r.top + r.height * 0.7).classList.contains('caption'))(document.querySelector('.w.table .caption').getBoundingClientRect())";
    await expectEq(under, true);
  }, '@table(caption="Memory")\n@header(a)\n@row(1)\n@end(table)\n\nEnd‸');
  const boxed = (cell) => `@callout(note)\n@table()\n@header(a; b)\n@row(${cell}; $x$)\n@row(5; <)\n@end(table)\n@end(callout)\n\nEnd`;
  await test("a key redraws its cell only, and leaves the page as a new drawing would", `${boxed("1")}‸`, async () => {
    const page = "document.querySelector('.editor').innerHTML";
    await clickIn('[data-cell="1,0"]');
    await press("End");
    await evaluate("window.__cells0 = [...document.querySelectorAll('[data-cell]')]");
    await type("q; (");
    await expectEq("[...document.querySelectorAll('[data-cell]')].map((c, i) => +(c === __cells0[i])).join('')", "11011");
    const now = await evaluate(page);
    const [text, caret] = [await evaluate("wasmBindings.rinee_text()"), await evaluate("wasmBindings.rinee_selection()[0]")];
    await load("");
    await load(text, caret);
    await expectEq(page, now);
    await clickIn('[data-cell="2,0"]');
    await type("z");
    await key("Backspace");
    await clickIn('[data-cell="1,0"]');
    await press("End");
  }, boxed(String.raw`1q\; ()‸`));
  await test("the controls take no room", "Top‸\n\n" + M(nine).replace("\n\nEnd", ""), async () => {
    const height = `document.querySelector(".scroller").scrollHeight + "/" + document.querySelector(".w.table").getBoundingClientRect().top`;
    await hover(await mid(".editor .b:first-child"));
    const before = await evaluate(height);
    await hover(await cellAt("2,2"));
    await shows(...all(3, 3));
    await expectEq(height, before);
  }, "Top‸\n\n" + M(nine).replace("\n\nEnd", ""));
  const twelve = `${nine}\n@row(7; 8; 9)`;
  await test("a row dragged is let go where it was when a key selects another", M(twelve) + "‸", async () => {
    await hover(await cellAt("1,0"));
    const to = await lift("Select row 2", await edgeOf("3,1", bottom));
    await press("ArrowDown");
    await mouseAt("mouseReleased", to);
    await cellsAre("2,0,2,0");
    await press("Enter");
  }, M(twelve.replace("4;", "4‸;")));
  await test("a row's handle selects it, ⇧ up to another", M(nine) + "‸", async () => {
    await hover(await cellAt("1,0"));
    await clickOn("Select row 2");
    await cellsAre("1,0,1,2");
    await hover(await cellAt("2,0"));
    await clickOn("Select row 3", { modifiers: 8 });
    await cellsAre("1,0,2,2");
    await expectEq("document.activeElement.className.includes('editor')", true);
    await press("Enter");
  }, M(nine.replace("1;", "1‸;")));
  await test("a column's handle selects it, ⇧ up to another", M(nine.replace("1;", "1‸;")), async () => {
    await hover(await mid(".editor .b:last-child"));
    await clickOn("Select column 1");
    await cellsAre("0,0,2,0");
    await hover(await cellAt("1,1"));
    await clickOn("Select column 2", { modifiers: 8 });
    await cellsAre("0,0,2,1");
    await press("Escape");
  }, M(nine).replace("\n\nEnd", "\n‸\nEnd"));
  await test("+ adds a last row, the caret in it", M(nine.replace("1;", "1‸;")), () => clickOn("Add a row"), M(nine + "\n@row(‸; ; )"));
  await test("+ adds a last column", T("a; b", "1‸; 2"), () => clickOn("Add a column"), T("a; b; ", "1‸; 2; "));
  await test("the pointer's table is acted on, not the caret's", T("a", "x‸", "\n\n") + T("b", "y"), async () => {
    await hover(await evaluate(`(r => [r.left + 9, r.top + 9])(document.querySelectorAll(".w.table td")[1].getBoundingClientRect())`));
    await clickOn("Add a row");
  }, T("a", "x", "\n\n") + T("b", "y)\n@row(‸"));
  await test("Edit Source over a table opens it", T("a; b", "1; 2") + "‸", async () => {
    await hover(await cellAt("1,1"));
    await clickOn("Edit Source");
    await sourceShows(true);
    await press("Home");
  }, T("a; b", "1; 2").replace("@header", "‸@header"));
  const merged = "@header(a; b)\n@row(1; 2)\n@row(3; 4)\n@row(^; 5)";
  const drawn = (rows) => `@table()\n${rows}\n@end(table)\n\nEnd`;
  await test("a row dragged takes those merged with it, past a line that shows where", drawn(merged) + "‸", async () => {
    await hover(await cellAt("2,1"));
    const to = await lift("Select row 3", await edgeOf("1,1", top));
    await cellsAre("2,0,3,1");
    const gap = await evaluate(`Math.abs(document.querySelector(".table-drop").getBoundingClientRect().top - document.querySelector('.w.table [data-cell="1,0"]').getBoundingClientRect().top)`);
    if (gap > 3) throw new Error(`the line is ${gap}px off`);
    await mouseAt("mouseReleased", to);
    await expectEq("document.querySelector('.table-drop')?.offsetWidth ?? 0", 0);
    await cellsAre("1,0,2,1");
    await press("Enter");
  }, drawn("@header(a; b)\n@row(3‸; 4)\n@row(^; 5)\n@row(1; 2)"));
  await test("a row dragged is put back in one undo step", drawn(merged) + "‸", async () => {
    await hover(await cellAt("1,1"));
    await mouseAt("mouseReleased", await lift("Select row 2", await edgeOf("3,1", bottom)));
    await expectEq(String.raw`wasmBindings.rinee_text().endsWith('@row(^; 5)\n@row(1; 2)\n@end(table)\n\nEnd')`, true);
    await menu("undo");
    await press("Escape");
  }, drawn(merged).replace("\n\nEnd", "\n‸\nEnd"));
  await test("a row isn't dropped inside merged rows, nor over the header", drawn(merged) + "‸", async () => {
    await hover(await cellAt("1,1"));
    await mouseAt("mouseReleased", await lift("Select row 2", await edgeOf("0,1", top)));
    await press("Escape");
  }, drawn(merged).replace("\n\nEnd", "\n‸\nEnd"));
  await test("a column dragged goes where the line is, its alignment too", T("a; b; c", "1; 2; 3").replace("()", "(align=[left, right, center])") + "‸", async () => {
    await hover(await cellAt("1,0"));
    await mouseAt("mouseReleased", await lift("Select column 1", await edgeOf("1,2", (r) => [r.right - 3, r.top + 5])));
    await press("Escape");
  }, T("b; c; a", "2; 3; 1").replace("()", "(align=[right, center, left])").replace("\n\nEnd", "\n‸\nEnd"));
  await test("Esc cancels a drag", drawn(merged) + "‸", async () => {
    await hover(await cellAt("1,1"));
    const to = await lift("Select row 2", await edgeOf("3,1", bottom));
    await press("Escape");
    await expectEq("document.querySelector('.table-drop')?.offsetWidth ?? 0", 0);
    await mouseAt("mouseReleased", to);
    await cellsAre("1,0,1,1");
    await press("Escape");
  }, drawn(merged).replace("\n\nEnd", "\n‸\nEnd"));
  await test("a drag let go away from the table changes nothing", drawn(merged) + "‸", async () => {
    await hover(await cellAt("1,1"));
    await mouseAt("mouseReleased", await lift("Select row 2", [5, 600]));
    await press("Escape");
  }, drawn(merged).replace("\n\nEnd", "\n‸\nEnd"));
  await test("a right click on a handle lists the table's actions for it", drawn(merged) + "‸", async () => {
    await hover(await cellAt("1,1"));
    same((await menuAt(await mid(button("Select row 2")))).includes("delete_rows"), true);
    await cellsAre("1,0,1,1");
    await menu("table:delete_rows");
    await press("Escape");
  }, drawn("@header(a; b)\n@row(3‸; 4)\n@row(^; 5)"));
  const thirty = T(new Array(30).fill("a long name").join("; "), new Array(30).fill("x").join("; "));
  await test("a column's handle is cut to what shows of a wide table", thirty + "‸", async () => {
    await hover(await cellAt("1,0"));
    await evaluate(`document.querySelector(".w.table .scroll").scrollLeft = 20`);
    await sleep(80);
    await expectEq(`(h => h.left >= document.querySelector(".w.table .scroll").getBoundingClientRect().left - 1)(document.querySelector('${button("Select column 1")}')?.getBoundingClientRect() ?? { left: 0 })`, true);
  }, thirty + "‸");
  await test("the selected cells have one outline round them", M(nine.replace("1;", "1‸;")), async () => {
    await press("Enter");
    await key("ArrowRight", { shift: true });
    await key("ArrowDown", { shift: true });
    await expectEq(`[...document.querySelectorAll("[aria-selected=true]")].map(c => c.dataset.edge).join("|")`, "top left|top right|bottom left|bottom right");
    await press("Enter");
  }, M(nine.replace("1;", "1‸;")));

  console.log("a CSV file's table");
  const csv = '@table("s.csv")';
  const withRows = async (rows = [["city", "people", "area"], ["Hue", "1", "2"], ["Hoi An", "3", "4"]]) => {
    await evaluate(`window.__rows = ${literal(JSON.stringify(rows))}; __rows = JSON.parse(__rows)`);
    await fresh();
    await waitFor(`document.querySelectorAll('.w.table [data-cell]').length === ${rows.length * rows[0].length}`);
  };
  const csvTest = (name, start, steps, expected) => test(name, start, async () => {
    await withRows();
    try {
      await steps();
    } finally {
      await evaluate("window.__rows = undefined");
    }
  }, expected);
  const clickCell = async (slot, options = {}) => {
    await clickIn(`.w.table [data-cell="${slot}"]`, { at: (r) => [r.left + 4, r.top + r.height / 2], ...options });
  };
  await csvTest("a click on a file's cell selects it, and typing, Enter and Backspace change nothing", `${csv}\n\nEnd‸`, async () => {
    await clickCell("1,1");
    await cellsAre("1,1,1,1");
    await type("x");
    await press("Enter");
    await cellsAre("1,1,1,1");
    await press("Backspace");
    await said("A CSV file's rows and cells can't be changed here.");
    await expectEq("document.querySelectorAll('.w.table').length", 1);
  }, `‸${csv}\n\nEnd`);
  await csvTest("arrows and Tab go over a file's cells, and Tab out of the last leaves", `${csv}\n\nEnd‸`, async () => {
    await clickCell("1,1");
    await press("ArrowDown", "ArrowLeft");
    await cellsAre("2,0,2,0");
    await press("Tab", "Tab");
    await cellsAre("2,2,2,2");
    await press("Tab");
    await cellsAre("");
    await type("x");
  }, `${csv}\nx‸\nEnd`);
  await csvTest("↓ and ↑ go from the text into a file's table, drawn", `Top‸\n\n${csv}\n\nEnd`, async () => {
    await press("ArrowDown", "ArrowDown");
    await cellsAre("0,0,0,0");
    await press("Escape", "ArrowUp");
    await expectEq("document.querySelectorAll('.w.table').length", 1);
    await cellsAre("2,0,2,0");
  }, `Top\n\n‸${csv}\n\nEnd`);
  await csvTest("a drag over a file's cells selects them, and copies as elsewhere", `${csv}\n\nEnd‸`, async () => {
    await dragOver(await cellAt("1,0"), await cellAt("2,1"));
    await cellsAre("1,0,2,1");
    same(await clip("copy"), "Hue\t1\nHoi An\t3 / <table><tr><td>Hue</td><td>1</td></tr><tr><td>Hoi An</td><td>3</td></tr></table>");
    same((await clip("cut")).split(" / ")[0], "Hue\t1\nHoi An\t3");
    await pasteText("x");
  }, `‸${csv}\n\nEnd`);
  await csvTest("a file's columns align, move and go, and come back", `${csv}\n\nEnd‸`, async () => {
    const text = (want) => expectEq("wasmBindings.rinee_text()", `${want}\n\nEnd`);
    await clickCell("1,1");
    await menu("table:align_right");
    await text('@table("s.csv", align=[left, right, left])');
    await menu("table:column_right");
    await text('@table("s.csv", columns=["city", "area", "people"], align=[left, left, right])');
    await cellsAre("1,2,1,2");
    await waitFor("document.querySelector('.w.table th:last-child').textContent === 'people'");
    await expectEq("document.querySelector('.w.table th:last-child').textContent", "people");
    await menu("table:delete_columns");
    await text('@table("s.csv", columns=["city", "area"], align=[left, left])');
    await cellsAre("1,1,1,1");
    for (let i = 0; i < 3; i++) await menu("undo");
    await cellsAre("1,1,1,1");
  }, `‸${csv}\n\nEnd`);
  await csvTest("moving a file's column twice at once moves it twice, the table drawn throughout", `${csv}\n\nEnd‸`, async () => {
    await clickCell("0,0");
    await evaluate(`window.__least = 9; new MutationObserver(() => { __least = Math.min(__least, document.querySelectorAll(".w.table").length); }).observe(document.querySelector(".editor"), { childList: true, subtree: true }); __listeners["menu"][0]({ payload: "table:column_right" }); __listeners["menu"][0]({ payload: "table:column_right" })`);
    await cellsAre("0,2,0,2");
    await sleep(80);
    await expectEq("__least", 1);
  }, `‸@table("s.csv", columns=["people", "area", "city"])\n\nEnd`);
  await csvTest("undo after the file was read again keeps its table drawn, the cells selected", `${csv}\n\nEnd‸`, async () => {
    await clickCell("1,0");
    await menu("table:column_right");
    await sleep(80);
    await fresh();
    await evaluate(`window.__least = 9; new MutationObserver(() => { __least = Math.min(__least, document.querySelectorAll(".w.table").length); }).observe(document.querySelector(".editor"), { childList: true, subtree: true })`);
    await menu("undo");
    await cellsAre("1,0,1,0");
    await sleep(80);
    await expectEq("__least", 1);
    await cellsAre("1,0,1,0");
  }, `‸${csv}\n\nEnd`);
  const held = '@table("s.csv", caption="Held")';
  // Undoes deleting the column of the cell `slot` once the file was read
  // again, its table held back; `then` is done before it is drawn.
  const undoDeleted = async (slot, then) => {
    await clickCell(slot);
    await menu("table:delete_columns");
    await waitFor("document.querySelectorAll('.w.table th').length === 2");
    await sleep(80);
    await fresh();
    await evaluate("window.__chartHeld = { caption: 'Held', until: new Promise(r => window.__letGo = r) }");
    await menu("undo");
    await expectEq("document.querySelectorAll('.w.table').length", 1);
    await then();
    await evaluate("window.__letGo(); window.__chartHeld = undefined");
    await waitFor("document.querySelectorAll('.w.table th').length === 3");
  };
  await csvTest("a file's column brought back is copied once it is drawn, never another", `${held}\n\nEnd‸`, async () => {
    await undoDeleted("1,0", async () => {
      await cellsAre("1,0,1,0");
      same(await clip("copy"), " / ");
      await said("The table is still being drawn. Copy again in a moment.");
      await press("ArrowRight");
      await cellsAre("1,1,1,1");
      same((await clip("copy")).split(" / ")[0], "1");
      await press("ArrowLeft");
    });
    await cellsAre("1,0,1,0");
    same((await clip("copy")).split(" / ")[0], "Hue");
  }, `‸${held}\n\nEnd`);
  await csvTest("a file's last column brought back is the one selected", `${held}\n\nEnd‸`, async () => {
    await undoDeleted("1,2", () => cellsAre("1,2,1,2"));
    await cellsAre("1,2,1,2");
    same((await clip("copy")).split(" / ")[0], "2");
  }, `‸${held}\n\nEnd`);
  await csvTest("composing on a file's cell changes nothing", `${csv}\n\nEnd‸`, async () => {
    await clickCell("1,1");
    await composeIn("に", "日本");
    await cellsAre("1,1,1,1");
  }, `‸${csv}\n\nEnd`);
  if (process.platform === "darwin") {
    await csvTest("the Mac's ⌃K and ⌃Y change nothing on a file's cell", `${csv}\n\n‸End`, async () => {
      await key("k", { ctrl: true });
      await clickCell("1,1");
      await key("k", { ctrl: true });
      await expectEq("wasmBindings.rinee_text()", `${csv}\n\n`);
      await key("y", { ctrl: true });
      await cellsAre("1,1,1,1");
    }, `‸${csv}\n\n`);
  }
  await csvTest("a file's column just moved is the one selected and copied, before it is drawn there", `${held}\n\nEnd‸`, async () => {
    await clickCell("1,0");
    await evaluate("window.__chartHeld = { caption: 'Held', until: new Promise(r => window.__letGo = r) }");
    await menu("table:column_right");
    await cellsAre("1,1,1,1");
    const seen = `document.querySelector(".w.table [aria-selected=true]")?.textContent`;
    await expectEq(seen, "Hue");
    same((await clip("copy")).split(" / ")[0], "Hue");
    await evaluate("window.__letGo(); window.__chartHeld = undefined");
    await waitFor("document.querySelector('.w.table th').textContent === 'people'");
    await expectEq(seen, "Hue");
    same((await clip("copy")).split(" / ")[0], "Hue");
  }, `‸@table("s.csv", columns=["people", "city", "area"], caption="Held")\n\nEnd`);
  await csvTest("a file's column deleted and another moved at once, the one selected is copied", `${held}\n\nEnd‸`, async () => {
    await withRows([["a", "b", "c", "d", "e"], ["A", "B", "C", "D", "E"]]);
    await clickCell("1,0");
    await evaluate("window.__chartHeld = { caption: 'Held', until: new Promise(r => window.__letGo = r) }");
    await menu("table:delete_columns");
    await cellsAre("1,0,1,0");
    same((await clip("copy")).split(" / ")[0], "B");
    await menu("table:column_right");
    await cellsAre("1,1,1,1");
    same((await clip("copy")).split(" / ")[0], "B");
    await evaluate("window.__letGo(); window.__chartHeld = undefined");
    await waitFor("document.querySelectorAll('.w.table td').length === 4");
    same((await clip("copy")).split(" / ")[0], "B");
  }, `‸@table("s.csv", columns=["c", "b", "d", "e"], caption="Held")\n\nEnd`);
  await csvTest("undo never shows one file's rows as another's", `${csv}\n\n@table("t.csv")‸`, async () => {
    const texts = "[...document.querySelectorAll('.w.table')].map((t) => t.textContent.slice(0, 4)).join()";
    await clickCell("0,1");
    await menu("table:column_right");
    await expectEq("wasmBindings.rinee_text()", `@table("s.csv", columns=["city", "area", "people"])\n\n@table("t.csv")`);
    await sleep(80);
    // The second table is of other rows now, and the first's old drawing gone.
    await evaluate("window.__rowsOf = { 't.csv': [['x', 'y', 'z'], ['7', '8', '9'], ['a', 'b', 'c']] }");
    await fresh();
    await waitFor("document.querySelectorAll('.w.table')[1]?.textContent.startsWith('xyz')");
    await evaluate("(() => { const r = document.querySelectorAll('.w.table')[1].querySelector('[data-cell=\"0,0\"]').getBoundingClientRect(); window.__at = [r.left + 4, r.top + r.height / 2]; })()");
    const [x, y] = await evaluate("__at");
    await mouseAt("mousePressed", [x, y]);
    await mouseAt("mouseReleased", [x, y]);
    await menu("table:align_right");
    await sleep(80);
    await evaluate(`window.__shown = []; new MutationObserver(() => __shown.push(${texts})).observe(document.querySelector(".editor"), { childList: true, subtree: true })`);
    await menu("undo");
    await menu("undo");
    await sleep(80);
    const mixed = await evaluate("__shown.filter((t) => !/^(city[^,]*)?(,?xyz[^,]*)?$/.test(t)).join(' | ')");
    if (mixed) throw new Error(`shown: ${mixed}`);
    await evaluate("window.__rowsOf = undefined");
  }, `‸${csv}\n\n@table("t.csv")`);
  await csvTest("a file's rows can't be changed, and it says so", `${csv}\n\nEnd‸`, async () => {
    await clickCell("1,1");
    await menu("table:row_below");
    await said("A CSV file's rows and cells can't be changed here.");
    same(await menuAt(await cellAt("2,2")), "source delete_columns column_left align_left align_center align_right select_row select_column select_table delete_table");
    await cellsAre("2,2,2,2");
  }, `‸${csv}\n\nEnd`);
  await csvTest("the controls of a file's table have no +, and move its columns", `${csv}\n\nEnd‸`, async () => {
    await hover(await cellAt("1,0"));
    await shows("Select row 2", "Select column 1", "Edit Source");
    await mouseAt("mouseReleased", await lift("Select column 1", await edgeOf("1,1", (r) => [r.right - 2, r.top + 5])));
    await cellsAre("0,1,2,1");
  }, `‸@table("s.csv", columns=["people", "city", "area"])\n\nEnd`);
  await csvTest("Edit Source of a file's table goes to its arguments, and back", `${csv}\n\nEnd‸`, async () => {
    await clickCell("1,1");
    await menu("table:source");
    await sourceShows(true);
    await expectEq(selection, `${csv.length - 1},${csv.length - 1}`);
    await menu("table:source");
    await sourceShows(false);
    await cellsAre("0,0,0,0");
    await menu("table:source");
  }, `${csv.slice(0, -1)}‸)\n\nEnd`);
  await csvTest("a caption over a file's table opens its source", '@table("s.csv", caption="C")\n\nEnd‸', async () => {
    await clickIn(".w.table .caption");
    await sourceShows(true);
  }, '@table("s.csv", caption="C"‸)\n\nEnd');
  await csvTest("a file that got shorter leaves the selection on its last row", `${csv}\n\nEnd‸`, async () => {
    await clickCell("2,2");
    await withRows([["city", "people"], ["Hue", "1"]]);
    await cellsAre("1,1,1,1");
    await press("ArrowUp");
    await cellsAre("0,1,0,1");
  }, `‸${csv}\n\nEnd`);
  await csvTest("a file that can't be drawn any more shows its source, the caret in it", `${csv}\n\nEnd‸`, async () => {
    await clickCell("2,2");
    await evaluate("window.__chartBroken = true");
    await fresh();
    await expectEq("document.querySelectorAll('.w.table').length", 0);
    await cellsAre("");
    await evaluate("window.__chartBroken = undefined");
    await type("x");
  }, `x‸${csv}\n\nEnd`);
  await test("a document that starts with a file's table opens with it drawn", "‸x", async () => {
    await evaluate("window.__rows = [['a', 'b'], ['1', '2']]");
    await fresh();
    await evaluate(`wasmBindings.rinee_load(${literal(csv + "\n\nEnd")})`);
    await waitFor("document.querySelectorAll('.w.table [data-cell]').length === 4");
    await cellsAre("0,0,0,0");
    await evaluate("window.__rows = undefined");
  }, `‸${csv}\n\nEnd`);

  console.log("task boxes");
  const boxes = "document.querySelectorAll('.w.lm.task').length";
  // A press on the `i`th task box, then a release there; a count-`n`
  // click as the `n`th of a multi-click.
  const clickBox = (i = 0, clickCount = 1) => clickIn(".w.lm.task", { i, clickCount });
  await test("clicking a task box checks it, leaving the caret", "- [ ] write\n\nEnd‸", async () => {
    await clickBox();
    await expectEq(boxes, 1);
  }, "- [x] write\n\nEnd‸");
  await test("clicking a checked box unchecks it", "- [x] write\n\nEnd‸", () => clickBox(), "- [ ] write\n\nEnd‸");
  await test("clicking a task box keeps the caret in its own text", "- [ ] wr‸ite", () => clickBox(), "- [x] wr‸ite");
  await test("clicking a task box keeps a selection elsewhere", "- [ ] a\n\n|some| text", () => clickBox(), "- [x] a\n\n|some| text");
  await test("clicking a task box only toggles its own item", "- [ ] a\n- [ ] b\n\nEnd‸", () => clickBox(1), "- [ ] a\n- [x] b\n\nEnd‸");
  const long = "- [ ] a\n\n" + "p\n\n".repeat(60) + "End";
  await test("clicking a task box in an unfocused editor focuses it without scrolling", long + "‸", async () => {
    await evaluate("document.querySelector('.editor').parentElement.scrollTop = 0; document.activeElement.blur()");
    const top = () => evaluate("document.querySelector('.w.lm.task').getBoundingClientRect().top");
    const before = await top();
    await clickBox();
    await expectEq("document.activeElement === document.querySelector('.editor')", true);
    const after = await top();
    if (Math.abs(after - before) > 1) throw new Error(`the box moved from ${before} to ${after}`);
  }, long.replace("[ ]", "[x]") + "‸");
  await test("a press on a task box released on its text changes nothing", "- [ ] write\n\nEnd‸", async () => {
    await mouseAt("mousePressed", await pointIn(".w.lm.task"));
    await sleep(30);
    await mouseAt("mouseReleased", await pointIn(".li .nb"));
    await sleep(50);
  }, "- [ ] write\n\nEnd‸");
  await test("text typed while a task box is pressed cancels the click", "- [ ] a\n\nb‸", async () => {
    const p = await pointIn(".w.lm.task");
    await mouseAt("mousePressed", p);
    await send("Input.insertText", { text: "z" });
    await sleep(30);
    await mouseAt("mouseReleased", p);
    await sleep(50);
  }, "- [ ] a\n\nbz‸");
  await test("composing while a task box is pressed cancels the click", "- [ ] a\n\nb‸", async () => {
    const p = await pointIn(".w.lm.task");
    await mouseAt("mousePressed", p);
    await send("Input.imeSetComposition", { text: "a", selectionStart: 1, selectionEnd: 1 });
    await sleep(20);
    await mouseAt("mouseReleased", p);
    await send("Input.insertText", { text: "a" });
    await sleep(50);
  }, "- [ ] a\n\nba‸");
  await test("another button's release does not complete a task box click", "- [ ] a\n\nb‸", async () => {
    const p = await pointIn(".w.lm.task");
    const right = (type, buttons) => send("Input.dispatchMouseEvent", { type, x: p[0], y: p[1], button: "right", buttons, clickCount: 1 });
    await right("mousePressed", 2);
    await send("Input.dispatchMouseEvent", { type: "mousePressed", x: p[0], y: p[1], button: "left", buttons: 3, clickCount: 1 });
    await sleep(30);
    await right("mouseReleased", 1);
    await sleep(30);
    await expectEq("wasmBindings.rinee_text()", "- [ ] a\n\nb");
    await mouseAt("mouseReleased", p);
    await sleep(50);
  }, "- [x] a\n\nb‸");
  await test("a task box pressed while the caret moves still toggles", "- [ ] a\n\nb‸", async () => {
    const p = await pointIn(".w.lm.task");
    await mouseAt("mousePressed", p);
    await evaluate("wasmBindings.rinee_select(9, 9)");
    await sleep(30);
    await mouseAt("mouseReleased", p);
    await sleep(50);
  }, "- [x] a\n\n‸b");
  await test("double-clicking a task box toggles it once", "- [ ] a\n\nb‸", async () => {
    await clickBox(0, 1);
    await clickBox(0, 2);
  }, "- [x] a\n\nb‸");
  await test("triple-clicking a task box toggles it once", "- [ ] a\n\nb‸", async () => {
    await clickBox(0, 1);
    await clickBox(0, 2);
    await clickBox(0, 3);
  }, "- [x] a\n\nb‸");
  await test("after a task box click, a double-click on a word selects it", "- [ ] a\n\nsome words‸", async () => {
    await clickBox();
    const word = (r) => [r.left + 5, r.top + r.height / 2];
    await clickIn(".editor .b.p", { at: word, clickCount: 1 });
    await clickIn(".editor .b.p", { at: word, clickCount: 2 });
  }, "- [x] a\n\n|some| words");
  await test("after a task box click and a key, a second press is the browser's", "- [ ] a\n\nsome words‸", async () => {
    await clickBox();
    await key("ArrowLeft");
    await clickIn(".editor .b.p", { at: (r) => [r.left + 5, r.top + r.height / 2], clickCount: 2 });
  }, "- [x] a\n\n|some| words");
  await test("undoing a task box click puts back the box and the caret", "- [ ] a\n\nb‸", async () => {
    await clickBox();
    await evaluate(`__listeners["menu"][0]({ payload: "undo" })`);
  }, "- [ ] a\n\nb‸");
  await test("redoing a task box click checks it again, the caret kept", "- [ ] a\n\nb‸", async () => {
    await clickBox();
    await evaluate(`__listeners["menu"][0]({ payload: "undo" })`);
    await evaluate(`__listeners["menu"][0]({ payload: "redo" })`);
  }, "- [x] a\n\nb‸");
  await test("shift-clicking a task box selects its marker", "- [ ] a\n\nb‸", () => clickIn(".w.lm.task", { modifiers: 8 }), "|- [ ] a\n\nb|");
  // Home goes to the start of the item's content, after the box; one more
  // step left enters the marker, which then shows as text.
  await test("Home in a task item leaves the box, and left from there shows the marker", "- [ ] wr‸ite", async () => {
    await key("Home");
    await sleep(30);
    await expectEq(boxes, 1);
    await key("ArrowLeft");
    await sleep(30);
    await expectEq(boxes, 0);
  }, "‸- [ ] write");
  await test("the caret at the start of a task's text leaves the box drawn", "- [ ] ‸write", async () => {
    await expectEq(boxes, 1);
    await key("ArrowLeft");
    await sleep(30);
    await expectEq(boxes, 1);
  }, "- [ ]‸ write");
  await test("the marker is edited as text, checking the box by hand", "- [ ] write‸", async () => {
    await evaluate("wasmBindings.rinee_select(3, 4)");
    await sleep(30);
    await expectEq(boxes, 0);
    await type("x");
  }, "- [x‸] write");

  console.log("acting on what the caret is in");
  await test("⌘Enter in a task item toggles it", "- [ ] wr‸ite", () => key("Enter", { cmd: true }), "- [x] wr‸ite");
  await test("⌘Enter in a link to a heading goes to it", "# Plan {#plan}\n\nSee [p‸](#plan)", () => key("Enter", { cmd: true }), "# ‸Plan {#plan}\n\nSee [p](#plan)");
  await test("⌘Enter in a web link opens it", "See [x‸](https://x.org/a)", async () => {
    await evaluate("__calls.length = 0");
    await key("Enter", { cmd: true });
    await sleep(50);
    await expectEq(calls("open_url"), "open_url");
  }, "See [x‸](https://x.org/a)");
  await test("⌘Enter in a link in a task item follows the link", "- [ ] see [x‸](https://x.org/a)", async () => {
    await evaluate("__calls.length = 0");
    await key("Enter", { cmd: true });
    await sleep(50);
    await expectEq(calls("open_url"), "open_url");
  }, "- [ ] see [x‸](https://x.org/a)");
  await test("a held ⌘Enter acts once", "- [ ] wr‸ite", async () => {
    const modifiers = process.platform === "darwin" ? 4 : 2;
    const enter = (type, autoRepeat) => send("Input.dispatchKeyEvent", { type, key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, modifiers, autoRepeat });
    await enter("keyDown", false);
    await enter("keyDown", true);
    await enter("keyUp", false);
  }, "- [x] wr‸ite");
  await test("⌘Enter elsewhere does nothing", "pla‸in", () => key("Enter", { cmd: true }), "pla‸in");
  await test("⌘Enter with a suggestion open acts, taking no suggestion", "- [ ] done ‸", async () => {
    await type(":tad");
    await sleep(80);
    await expectEq("document.querySelectorAll('.completion').length", 1);
    await key("Enter", { cmd: true });
  }, "- [x] done :tad‸");

  console.log("recovery");
  await test("unsaved work is copied for recovery after a pause", "draft|", async () => {
    await type("s");
    await sleep(2300);
    await expectEq("JSON.stringify(__args.save_recovery)", JSON.stringify({ text: "drafts" }));
  }, "drafts|");
  {
    await reloadApp({ recovery: { path: "/docs/a.rin", text: "saved plus more" }, disk: "saved" });
    const ok = (await evaluate("wasmBindings.rinee_text()")) === "saved plus more"
      && (await evaluate("document.querySelector('.status-file').textContent")).includes("edited")
      && !(await evaluate("__calls.includes('clear_recovery')"));
    await evaluate("document.execCommand('undo')");
    results.push(ok);
    console.log(ok ? "  ok  restores unsaved work at launch, as unsaved changes" : "FAIL  restores unsaved work at launch");
  }
  {
    await reloadApp({ recovery: { path: null, text: "lost" }, answer: "Discard" });
    await sleep(50);
    // The dialog took the focus: the editor has it back, ready to type.
    const ok = (await evaluate("wasmBindings.rinee_text()")) === "" && (await evaluate("__calls.includes('clear_recovery')"))
      && (await evaluate("document.activeElement?.classList.contains('editor') ?? false"));
    results.push(ok);
    console.log(ok ? "  ok  declining a restore discards the copy" : "FAIL  declining a restore discards the copy");
  }

  console.log("changes on disk");
  const openFile = async (path) => {
    await evaluate(`__listeners["open-file"][0]({ payload: ${JSON.stringify(path)} })`);
    await sleep(100);
  };
  {
    await reloadApp({ disk: "mine", conflict: true, answer: "Replace" });
    await openFile("/docs/a.rin");
    await evaluate("document.querySelector('.editor').focus()");
    await type("!");
    await evaluate(`__listeners["menu"][0]({ payload: "save" })`);
    await sleep(150);
    const writes = await evaluate("JSON.stringify(__calls.filter(c => c === 'write_file'))");
    const clean = !(await evaluate("document.querySelector('.status-file').textContent")).includes("edited");
    const ok = writes === JSON.stringify(["write_file", "write_file"]) && clean;
    results.push(ok);
    console.log(ok ? "  ok  saving over an outside change asks first" : `FAIL  saving over an outside change asks first (${writes}, clean=${clean})`);
  }
  {
    await reloadApp({ disk: "old", modified: 5 });
    await openFile("/docs/a.rin");
    await evaluate(`sessionStorage.setItem("disk", JSON.stringify("new text")); sessionStorage.setItem("modified", "7")`);
    await evaluate("window.dispatchEvent(new Event('focus'))");
    await sleep(150);
    const text = await evaluate("wasmBindings.rinee_text()");
    const ok = text === "new text";
    results.push(ok);
    console.log(ok ? "  ok  a clean document reloads when its file changes" : `FAIL  a clean document reloads when its file changes (${JSON.stringify(text)})`);
  }
  {
    // A window in use leaves its document alone and asks for a new window.
    await reloadApp({ disk: "other" });
    await type("mine");
    await openFile("/docs/b.rin");
    const text = await evaluate("wasmBindings.rinee_text()");
    const args = await evaluate("JSON.stringify(__args.open_in_new_window ?? null)");
    const ok = text === "mine" && args === JSON.stringify({ path: "/docs/b.rin" }) && !(await evaluate("__calls.includes('read_file')"));
    results.push(ok);
    console.log(ok ? "  ok  a file opened from outside gets its own window when this one is in use" : `FAIL  a file opened from outside gets its own window (${JSON.stringify(text)}, ${args})`);
  }
  {
    // File › Open follows the same rule, without asking about this window's work.
    await reloadApp({ disk: "other" });
    await type("mine");
    await evaluate(`window.__openPath = "/docs/c.rin"; __listeners["menu"][0]({ payload: "open" })`);
    await sleep(150);
    await evaluate("window.__openPath = null");
    const text = await evaluate("wasmBindings.rinee_text()");
    const args = await evaluate("JSON.stringify(__args.open_in_new_window ?? null)");
    const ok = text === "mine" && args === JSON.stringify({ path: "/docs/c.rin" }) && !(await evaluate("__calls.includes('message')"));
    results.push(ok);
    console.log(ok ? "  ok  File › Open puts a file in a new window when this one is in use" : `FAIL  File › Open puts a file in a new window (${JSON.stringify(text)}, ${args})`);
  }
  {
    // Dropped documents: the first fills this blank window, the next gets its own.
    await reloadApp({ disk: "dropped" });
    await evaluate(`__listeners["tauri://drag-drop"][0]({ payload: { paths: ["/docs/d.rin", "/docs/e.rin"], position: { x: 10, y: 10 } } })`);
    await sleep(200);
    const text = await evaluate("wasmBindings.rinee_text()");
    const read = await evaluate("JSON.stringify(__args.read_file)");
    const other = await evaluate("JSON.stringify(__args.open_in_new_window ?? null)");
    const ok = text === "dropped" && read === JSON.stringify({ path: "/docs/d.rin" }) && other === JSON.stringify({ path: "/docs/e.rin" });
    results.push(ok);
    console.log(ok ? "  ok  dropped documents open like any other" : `FAIL  dropped documents open like any other (${JSON.stringify(text)}, ${read}, ${other})`);
  }
  for (const [answer, want, clean] of [["Revert", "saved", true], ["Cancel", "saved!", false]]) {
    // Revert to Saved: asks, then reloads the file (or keeps the changes).
    await reloadApp({ disk: "saved", answer });
    await openFile("/docs/r.rin");
    await evaluate("document.querySelector('.editor').focus()");
    await key("End");
    await type("!");
    await evaluate(`__listeners["menu"][0]({ payload: "revert" })`);
    await sleep(150);
    const text = await evaluate("wasmBindings.rinee_text()");
    const edited = (await evaluate("document.querySelector('.status-file').textContent")).includes("edited");
    const ok = text === want && edited === !clean;
    results.push(ok);
    console.log(ok ? `  ok  Revert to Saved, answered ${answer}` : `FAIL  Revert to Saved, answered ${answer} (${JSON.stringify(text)}, edited=${edited})`);
  }
  {
    // Save As offers the open file's own name.
    await reloadApp({ disk: "# Plan", savePath: null });
    await openFile("/docs/a.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "save_as" })`);
    await sleep(100);
    const name = await evaluate("__args.dialog_save?.defaultPath");
    results.push(name === "/docs/a.rin");
    console.log(name === "/docs/a.rin" ? "  ok  Save As offers the file's own name" : `FAIL  Save As offers the file's own name (${name})`);
  }
  {
    // An image still being found beside the old file when the document is
    // saved elsewhere is not shown: it isn't beside the new one.
    await reloadApp({ disk: "Start\n\n@img(\"late.png\")", savePath: "/new/b.rin" });
    await evaluate(`window.__asked = []; window.__imageSrc = async (args) => {
      __asked.push(args.docPath);
      if (args.docPath !== "/old/a.rin") throw "unavailable";
      await new Promise(r => setTimeout(r, 400));
      return { src: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", size: [1, 1] };
    }`);
    await evaluate(`__listeners["open-file"][0]({ payload: "/old/a.rin" })`);
    await sleep(50);
    await evaluate(`__listeners["menu"][0]({ payload: "save_as" })`);
    await sleep(700);
    const shown = await evaluate("!!document.querySelector('.editor img[src^=\"data:\"]')");
    const asked = await evaluate("__asked.join()");
    await evaluate("window.__imageSrc = null");
    const ok = !shown && asked === "/old/a.rin,/new/b.rin";
    results.push(ok);
    console.log(ok ? "  ok  an image found beside the old file is not shown after Save As" : `FAIL  an image found beside the old file is not shown after Save As (shown ${shown}, asked ${asked})`);
  }
  {
    // An image stored beside the old file while the document is saved
    // elsewhere is not linked: its address is from the old folder.
    await reloadApp({ disk: "Start", savePath: "/new/b.rin" });
    await evaluate(`__listeners["open-file"][0]({ payload: "/old/a.rin" })`);
    await sleep(100);
    await evaluate(`window.__saveImage = async (args) => { await new Promise(r => setTimeout(r, 300)); return "assets/" + args.name; }`);
    await pasteImage("late.png");
    await sleep(50);
    await evaluate(`__listeners["menu"][0]({ payload: "save_as" })`);
    await sleep(600);
    const text = await evaluate("wasmBindings.rinee_text()");
    const said = await evaluate("document.querySelector('.status-msg')?.textContent");
    // The copy stored beside the old file is taken back.
    const removed = await evaluate("JSON.stringify(__args.remove_asset ?? null)");
    await evaluate("window.__saveImage = null");
    const ok = text === "Start" && said === "The document moved while its images were stored: add them again"
      && removed === JSON.stringify({ docPath: "/old/a.rin", path: "assets/late.png" });
    results.push(ok);
    console.log(ok ? "  ok  an image stored beside the old file is not linked after Save As, and is removed" : `FAIL  an image stored beside the old file is not linked after Save As (${JSON.stringify(text)}, ${JSON.stringify(said)}, ${removed})`);
  }
  for (const [text, expected] of [["Notes\n\n## Q3 *Report*: draft\n", "Q3 Report draft.rin"], ["Just text.", "Untitled.rin"]]) {
    // A document not saved yet is offered a name from its first heading.
    await reloadApp({ savePath: null });
    await load(text);
    await evaluate(`__listeners["menu"][0]({ payload: "save" })`);
    await sleep(100);
    const name = await evaluate("__args.dialog_save?.defaultPath");
    results.push(name === expected);
    console.log(name === expected ? `  ok  Save offers ${expected}` : `FAIL  Save offers ${expected} (${name})`);
  }
  {
    // Print sends the document's analysis, and says when the PDF has warnings.
    await reloadApp({ disk: "# Plan", printWarnings: ["image x.png was not found"] });
    await openFile("/docs/p.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "print" })`);
    await sleep(100);
    const args = await evaluate("JSON.stringify((({ docPath, title, frame }) => ({ docPath, title, frame: frame > 29 }))(__args.print_pdf))");
    const msg = await evaluate("document.querySelector('.status-msg').textContent");
    const ok = args === JSON.stringify({ docPath: "/docs/p.rin", title: "p.rin", frame: true })
      && msg === "Printing with 1 warning(s): image x.png was not found";
    results.push(ok);
    console.log(ok ? "  ok  Print sends the document as a PDF" : `FAIL  Print sends the document (${args}, ${msg})`);
  }
  {
    // Warnings of a revision edited since are not said: their lines may be others now.
    await reloadApp({ disk: "# Plan", printWarnings: ["line 1: image x.png was not found"] });
    await openFile("/docs/p.rin");
    await evaluate("void (window.__printHeld = new Promise((r) => { window.__releasePrint = r; }))");
    await evaluate(`__listeners["menu"][0]({ payload: "print" })`);
    await sleep(100);
    await type("!");
    await evaluate("window.__releasePrint()");
    await sleep(100);
    const msg = await evaluate("document.querySelector('.status-msg')?.textContent ?? ''");
    const ok = !msg.includes("warning");
    results.push(ok);
    console.log(ok ? "  ok  Print does not say warnings of an edited revision" : `FAIL  Print warnings of an edited revision (${msg})`);
  }
  {
    // Show in Finder: an untitled document says to save first; a saved one asks the backend.
    await reloadApp({ disk: "saved" });
    await evaluate(`__listeners["menu"][0]({ payload: "show_in_folder" })`);
    await sleep(50);
    const msg = await evaluate("document.querySelector('.status-msg').textContent");
    const askedBefore = await evaluate("__calls.includes('show_in_folder')");
    await openFile("/docs/f.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "show_in_folder" })`);
    await sleep(50);
    const args = await evaluate("JSON.stringify(__args.show_in_folder)");
    const ok = msg === "This document has no file yet: save it first" && !askedBefore && args === JSON.stringify({ path: "/docs/f.rin" });
    results.push(ok);
    console.log(ok ? "  ok  Show in Finder shows the document's file" : `FAIL  Show in Finder (${msg}, ${askedBefore}, ${args})`);
  }
  {
    // A file another window already shows is brought forward, not reopened.
    await reloadApp({ disk: "other", shown: true });
    await openFile("/docs/b.rin");
    const calls = await evaluate("JSON.stringify(__calls.filter(c => ['read_file', 'open_in_new_window'].includes(c)))");
    const asked = await evaluate("JSON.stringify(__args.show_document)");
    const ok = calls === "[]" && asked === JSON.stringify({ path: "/docs/b.rin" });
    results.push(ok);
    console.log(ok ? "  ok  a file already open in a window brings that window forward" : `FAIL  a file already open brings its window forward (${calls}, ${asked})`);
  }

  console.log("insert menu");
  {
    await reloadApp();
    await load("Intro", 5);
    await evaluate(`__listeners["menu"][0]({ payload: "insert:table" })`);
    await sleep(50);
    await type("Tool");
    const text = await evaluate("wasmBindings.rinee_text()");
    const want = "Intro\n\n@table()\n@header(Tool; Column)\n@row(Cell; Cell)\n@end(table)";
    const ok = text === want;
    results.push(ok);
    console.log(ok ? "  ok  a table goes in after the paragraph, its first header selected" : `FAIL  insert table\n      got ${JSON.stringify(text)}`);
  }

  {
    await load("Claim.", 5);
    await evaluate(`__listeners["menu"][0]({ payload: "insert_footnote" })`);
    await sleep(50);
    await type("Source.");
    const text = await evaluate("wasmBindings.rinee_text()");
    const ok = text === "Claim[^1].\n\n[^1]: Source.";
    results.push(ok);
    console.log(ok ? "  ok  a footnote gets its marker and a definition to type" : `FAIL  insert footnote\n      got ${JSON.stringify(text)}`);
  }

  {
    await load("# Report", 8);
    await evaluate(`__listeners["menu"][0]({ payload: "document_info" })`);
    await sleep(50);
    await type("Q3 benchmark");
    const text = await evaluate("wasmBindings.rinee_text()");
    const ok = /^---\ntitle: Q3 benchmark\nauthor: \ndate: \d{4}-\d{2}-\d{2}\n---\n\n# Report$/.test(text);
    results.push(ok);
    console.log(ok ? "  ok  document info starts the file with dated front matter" : `FAIL  document info\n      got ${JSON.stringify(text)}`);
  }

  {
    await load("See $\\alpha$ here.\n\nEnd", 23);
    await sleep(150);
    const title = await evaluate("document.querySelector('.math-error')?.title");
    const ok = title === "`\\` escapes ASCII punctuation only; write `@alpha`";
    results.push(ok);
    console.log(ok ? "  ok  a formula that doesn't parse says why" : `FAIL  math error (${title})`);
  }
  {
    // A formula is typeset once the caret is elsewhere; one the PDF sets
    // as written stays as its source.
    await load("Ship $drawn$ and $raw$.\n\nEnd", 28);
    await sleep(150);
    const drawn = await evaluate("document.querySelectorAll('.w.math > svg.drawn').length");
    const raw = await evaluate("[...document.querySelectorAll('.mathsrc')].map(e => e.textContent).join('|')");
    await evaluate("wasmBindings.rinee_select(7, 7)");
    await sleep(150);
    const editing = await evaluate("document.querySelectorAll('.w.math > svg.drawn').length");
    const ok = drawn === 1 && raw === "$raw$" && editing === 0;
    results.push(ok);
    console.log(ok ? "  ok  formulas are typeset away from the caret" : `FAIL  typeset math (${drawn}, ${JSON.stringify(raw)}, ${editing})`);
  }

  {
    const attr = "document.querySelector('.editor').getAttribute('spellcheck')";
    const before = await evaluate(attr);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_spellcheck" })`);
    const off = await evaluate(attr);
    const menu = await evaluate("JSON.stringify(__args.set_menu_checked)");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_spellcheck" })`);
    const on = await evaluate(attr);
    const ok = before === "true" && off === "false" && on === "true"
      && menu === '{"id":"toggle_spellcheck","checked":false}';
    results.push(ok);
    console.log(ok ? "  ok  spell checking is on and can be turned off" : `FAIL  spellcheck (${before}, ${off}, ${on}, ${menu})`);
  }
  {
    // Changed in another window: this one follows, without telling the menu again.
    const attr = "document.querySelector('.editor').getAttribute('spellcheck')";
    await evaluate("__calls.length = 0");
    await evaluate(`__listeners["setting"][0]({ payload: { id: "toggle_spellcheck", checked: false } })`);
    const off = await evaluate(attr);
    await evaluate(`__listeners["setting"][0]({ payload: { id: "toggle_spellcheck", checked: true } })`);
    const on = await evaluate(attr);
    const told = await evaluate("__calls.includes('set_menu_checked')");
    const ok = off === "false" && on === "true" && !told;
    results.push(ok);
    console.log(ok ? "  ok  a setting changed in another window applies here" : `FAIL  a setting changed elsewhere (${off}, ${on}, ${told})`);
  }
  await test("bracket pairing can be turned off", "See |", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_pair_brackets" })`);
    await type("(x");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_pair_brackets" })`);
    await type(" [");
  }, "See (x [|]");
  await test("with bracket pairing off, Enter adds no closer", "@math()|", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_pair_brackets" })`);
    await key("Enter");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_pair_brackets" })`);
  }, "@math()\n|");

  await test("Increase and Decrease Heading Level step a line along the heading ladder", "Plan|", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "heading_up" })`);
    await evaluate(`__listeners["menu"][0]({ payload: "heading_up" })`);
    await evaluate(`__listeners["menu"][0]({ payload: "heading_down" })`);
    await evaluate(`__listeners["menu"][0]({ payload: "heading_up" })`);
  }, "##### Plan|");
  for (const [name, start, id, end] of [
  ]) {
    await test(name, start, async () => {
      await evaluate(`__listeners["menu"][0]({ payload: "${id}" })`);
      await sleep(30);
    }, end);
  }

  {
    // Select All (the native one, as in the app) takes the syntax hidden
    // at either end of the document.
    const src = "## Results\n\nWe were **faster**\n";
    await load(src, src.indexOf("We"));
    await key("a", { cmd: true, commands: ["SelectAll"] });
    await sleep(30);
    const sel = (await state()).sel;
    // Only the last word: its closing "**" stays out.
    await load(src, src.indexOf("faster"), src.indexOf("faster") + 6);
    const word = (await state()).sel;
    const ok = sel.join() === `0,${src.length}` && word.join() === `${src.indexOf("faster")},${src.indexOf("faster") + 6}`;
    results.push(ok);
    console.log(ok ? "  ok  Select All takes the hidden syntax at the ends" : `FAIL  select all (${sel} / ${word})`);
  }

  {
    await reloadApp({ disk: "See [the ideas]" });
    await openFile("/docs/notes/plan.rin");
    await evaluate(`window.__under = ["/docs/notes/plan.rin", "/docs/notes/ideas.rin", "/docs/notes/old/team notes.rin"]`);
    await evaluate("document.querySelector('.editor').focus(); wasmBindings.rinee_select(15, 15)");
    await type("(");
    await sleep(80);
    const all = await evaluate("[...document.querySelectorAll('.completion li .completion-label')].map(l => l.textContent).join(' / ')");
    await type("te");
    await sleep(80);
    const some = await evaluate("[...document.querySelectorAll('.completion li .completion-label')].map(l => l.textContent).join(' / ')");
    await key("Enter");
    const s = await state();
    await evaluate("window.__under = null");
    const ok = all === "ideas.rin / old/team%20notes.rin" && some === "old/team%20notes.rin"
      && s.text === "See [the ideas](old/team%20notes.rin)";
    results.push(ok);
    console.log(ok ? "  ok  a link's path suggests the documents nearby" : `FAIL  link paths (${all} | ${some} | ${JSON.stringify(s)})`);
  }
  {
    await reloadApp({ disk: "A chart:\n\n@img" });
    await openFile("/docs/notes/plan.rin");
    await evaluate(`window.__under = ["/docs/notes/ideas.rin"]; window.__images = ["/docs/notes/my shots/chart 1.png", "/docs/notes/logo.svg"]`);
    await evaluate("document.querySelector('.editor').focus(); wasmBindings.rinee_select(14, 14)");
    // A name with a space, which the string holds as it is; taking it
    // closes the string.
    await type("(\"my sh");
    await sleep(80);
    const shown = await evaluate("[...document.querySelectorAll('.completion li .completion-label')].map(l => l.textContent).join(' / ')");
    await key("Enter");
    const s = await state();
    await evaluate("window.__under = null; window.__images = null");
    const ok = shown === "my shots/chart 1.png" && s.text === "A chart:\n\n@img(\"my shots/chart 1.png\")" && s.sel[0] === 37;
    results.push(ok);
    console.log(ok ? "  ok  an image's path suggests the pictures nearby" : `FAIL  image paths (${shown} | ${JSON.stringify(s)})`);
  }

  {
    await reloadApp({ disk: "Sales:\n\n@chart" });
    await openFile("/docs/notes/plan.rin");
    await evaluate(`window.__images = ["/docs/notes/sales.png"]; window.__data = ["/docs/notes/data/sales 2026.csv"]`);
    await evaluate("document.querySelector('.editor').focus(); wasmBindings.rinee_select(15, 15)");
    await type("(\"sal");
    await sleep(80);
    const shown = await evaluate("[...document.querySelectorAll('.completion li .completion-label')].map(l => l.textContent).join(' / ')");
    await key("Enter");
    const s = await state();
    await evaluate("window.__images = null; window.__data = null");
    const ok = shown === "data/sales 2026.csv" && s.text === "Sales:\n\n@chart(\"data/sales 2026.csv\")" && s.sel[0] === 36;
    results.push(ok);
    console.log(ok ? "  ok  a chart's path suggests the CSV files nearby" : `FAIL  chart paths (${shown} | ${JSON.stringify(s)})`);
  }

  {
    await reloadApp({ css: ".editor { color: rgb(0, 128, 128) }" });
    await load("Teal");
    const color = await evaluate("getComputedStyle(document.querySelector('.editor')).color");
    const tags = await evaluate("document.querySelectorAll('style#custom-css').length");
    // Edited while away: returning to the window shows it.
    await evaluate(`sessionStorage.setItem("css", JSON.stringify(".editor { color: rgb(128, 0, 0) }")); dispatchEvent(new Event("focus"))`);
    await sleep(80);
    const edited = await evaluate("getComputedStyle(document.querySelector('.editor')).color");
    await evaluate(`sessionStorage.setItem("css", JSON.stringify("")); dispatchEvent(new Event("focus"))`);
    await sleep(80);
    const removed = await evaluate("document.querySelectorAll('style#custom-css').length");
    await reloadApp();
    const none = await evaluate("document.querySelectorAll('style#custom-css').length");
    await evaluate(`__listeners["menu"][0]({ payload: "open_custom_css" })`);
    await sleep(50);
    const opened = await evaluate("__calls.includes('open_custom_css')");
    const ok = color === "rgb(0, 128, 128)" && tags === 1 && edited === "rgb(128, 0, 0)" && removed === 0 && none === 0 && opened;
    results.push(ok);
    console.log(ok ? "  ok  custom.css restyles the editor, again on returning to it" : `FAIL  custom css (${color}, ${tags}, ${edited}, ${removed}, ${none}, ${opened})`);
  }

  {
    // An address in angle brackets is a link to it; a bare one is text.
    const src = "Visit <https://x.org/a>, <me@z.io> or https://y.org.\n\nend";
    await load(src, src.length);
    await sleep(50);
    const shown = await evaluate("[...document.querySelectorAll('.editor .link')].map(l => l.dataset.href + '=' + l.innerText).join('|')");
    const ok = shown === "https://x.org/a=https://x.org/a|mailto:me@z.io=me@z.io";
    results.push(ok);
    console.log(ok ? "  ok  an address in angle brackets is a link" : `FAIL  autolink (${shown})`);
  }

  {
    // A link's title is its tooltip.
    const src = '[site](https://x.org "The site") and [ref](https://y.org "Ref")\n\nend';
    await load(src, src.length);
    await sleep(50);
    const shown = await evaluate("[...document.querySelectorAll('.editor .link')].map(l => l.title).join('|')");
    const ok = shown === "The site|Ref";
    results.push(ok);
    console.log(ok ? "  ok  a link's title is its tooltip" : `FAIL  link title (${shown})`);
  }

  {
    // A `;` in a table's code is the code's: it ends no cell.
    const coded = "@table()\n@header(a; b)\n@row(`x ; y`; z)\n@end(table)\n\nend";
    await load(coded, coded.length);
    await sleep(50);
    const shown = await evaluate("document.querySelector('.editor .table code').innerText");
    const ok = shown === "x ; y";
    results.push(ok);
    console.log(ok ? "  ok  a semicolon in a table's code is the code's" : `FAIL  table semicolon (${shown})`);
  }

  {
    // Increase Contrast, in both themes.
    const muted = "getComputedStyle(document.documentElement).getPropertyValue('--muted').trim()";
    const plain = await evaluate(muted);
    await send("Emulation.setEmulatedMedia", { features: [...LIGHT, { name: "prefers-contrast", value: "more" }] });
    const light = await evaluate(muted);
    await evaluate("document.documentElement.setAttribute('data-theme', 'dark')");
    const dark = await evaluate(muted);
    await evaluate("document.documentElement.removeAttribute('data-theme')");
    await send("Emulation.setEmulatedMedia", { features: LIGHT });
    const ok = plain === "#8b949e" && light === "#57606a" && dark === "#adb5bd";
    results.push(ok);
    console.log(ok ? "  ok  Increase Contrast strengthens faint text" : `FAIL  contrast (${plain} ${light} ${dark})`);
  }
  {
    // Windows High Contrast: a toggle that is on, a picked item and
    // highlighted text stay visible in the theme's colors.
    const probe = `(() => {
      const sys = c => { const d = document.createElement("div"); d.style.color = c; document.body.append(d); const v = getComputedStyle(d).color; d.remove(); return v; };
      const el = (html) => { const t = document.createElement("div"); t.innerHTML = html; document.body.append(t); const e = t.firstElementChild; const v = getComputedStyle(e).backgroundColor; t.remove(); return v; };
      const hl = sys("Highlight");
      return [el('<button class="find-opt active">x</button>') === hl, el('<button class="quick-item picked">x</button>') === hl,
        el('<button class="outline-item current">x</button>') === hl, el('<mark class="i">x</mark>') !== sys("Canvas"),
        el('<button class="swatch" style="background:#ff0000"></button>')].join(",");
    })()`;
    await send("Emulation.setEmulatedMedia", { features: [...LIGHT, { name: "forced-colors", value: "active" }] });
    const forced = await evaluate(probe);
    await send("Emulation.setEmulatedMedia", { features: LIGHT });
    const ok = forced === "true,true,true,true,rgb(255, 0, 0)";
    results.push(ok);
    console.log(ok ? "  ok  High Contrast keeps picked items, toggles, highlights and swatches visible" : `FAIL  forced colors (${forced})`);
  }

  console.log("export");
  {
    await reloadApp();
    await evaluate(`__listeners["menu"][0]({ payload: "export_pdf_again" })`);
    await sleep(100);
    await evaluate(`__listeners["menu"][0]({ payload: "export_pdf_again" })`);
    await sleep(100);
    const seen = await evaluate(calls("dialog_save", "export_pdf"));
    const out = await evaluate("__args.export_pdf?.outPath");
    const ok = seen === "dialog_save,export_pdf,export_pdf" && out === "/docs/report.rin";
    results.push(ok);
    console.log(ok ? "  ok  exporting again reuses the last PDF's path" : `FAIL  export again (${seen}, ${out})`);
  }
  {
    // A document with errors isn't sent: its first error is selected and said.
    await reloadApp();
    await load("# T\n\nSee $x + (y$ and $(z$.\n");
    await sleep(100);
    await evaluate(`__listeners["menu"][0]({ payload: "export_pdf" })`);
    await sleep(100);
    await evaluate(`__listeners["menu"][0]({ payload: "print" })`);
    await sleep(100);
    const seen = await evaluate(calls("dialog_save", "export_pdf", "print_pdf"));
    const msg = await evaluate("document.querySelector('.status-msg').textContent");
    // In the first formula, `x + (y`.
    const selected = await evaluate("JSON.stringify(Array.from(wasmBindings.rinee_selection()))");
    const [from, to] = JSON.parse(selected);
    const ok = seen === "" && msg === "Fix the errors first: Line 3: unclosed `(` (and 1 more errors)"
      && from >= 10 && from < to && to <= 16;
    results.push(ok);
    console.log(ok ? "  ok  a document with errors is neither exported nor printed" : `FAIL  errors stop export (${seen}, ${msg}, ${selected})`);
  }
  {
    await reloadApp();
    await load("@code(mermaid)\nflowchart LR\n  A --> B\n@end(code)\n\nnext");
    await sleep(150);
    const shown = await evaluate("document.querySelector('.editor .src.lang-mermaid')?.textContent");
    const ok = shown === "flowchart LR\n  A --> B";
    results.push(ok);
    console.log(ok ? "  ok  a mermaid block stays code" : `FAIL  mermaid code (${JSON.stringify(shown)})`);
  }
  {
    await reloadApp();
    const look = `[document.documentElement.dataset.theme ?? "", getComputedStyle(document.documentElement).getPropertyValue("--bg").trim(), localStorage.getItem("rinee.theme")].join(" ")`;
    const seen = [];
    for (const id of ["theme_dark", "theme_light", "theme_system"]) {
      await evaluate(`__listeners["menu"][0]({ payload: "${id}" })`);
      await sleep(50);
      seen.push(await evaluate(look));
    }
    // The page takes a chosen look (the other one than the system's)
    // before the editor has loaded at all.
    const systemDark = await evaluate(`matchMedia("(prefers-color-scheme: dark)").matches`);
    await evaluate(`localStorage.setItem("rinee.theme", "${systemDark ? "theme_light" : "theme_dark"}")`);
    await send("Network.setBlockedURLs", { urls: ["*/.well-known/trunk/ws*", "*.wasm"] });
    await send("Page.reload");
    await sleep(500);
    const early = await evaluate(`[typeof wasmBindings, getComputedStyle(document.documentElement).getPropertyValue("--bg").trim()].join(" ")`);
    await send("Network.setBlockedURLs", { urls: ["*/.well-known/trunk/ws*"] });
    await evaluate(`localStorage.removeItem("rinee.theme")`);
    await reloadApp();
    seen.push(early);
    // System follows whatever this machine is set to.
    const systemBg = systemDark ? "#1c1e21" : "#ffffff";
    const ok = JSON.stringify(seen) === JSON.stringify(["dark #1c1e21 theme_dark", "light #ffffff theme_light", ` ${systemBg} theme_system`, `undefined ${systemDark ? "#ffffff" : "#1c1e21"}`]);
    results.push(ok);
    console.log(ok ? "  ok  View › Appearance switches between dark, light and the system's look" : `FAIL  appearance (${JSON.stringify(seen)})`);
  }
  {
    await reloadApp({ disk: "Other text" });
    await evaluate(`window.__docs = ["/docs/a.rin", "/docs/b.rin"]`);
    await openFile("/docs/a.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(100);
    const items = await evaluate(`[...document.querySelectorAll(".files .outline-item")].map(b => b.textContent + (b.getAttribute("aria-current") === "page" ? "*" : ""))`);
    await evaluate(`document.querySelectorAll(".files .outline-item")[1].click()`);
    await sleep(150);
    const read = await evaluate("JSON.stringify(__args.read_file)");
    const now = await evaluate(`[...document.querySelectorAll(".files .outline-item")].map(b => b.getAttribute("aria-current") === "page")`);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); window.__docs = null`);
    const ok = JSON.stringify(items) === '["a.rin*","b.rin"]' && read === JSON.stringify({ path: "/docs/b.rin" })
      && JSON.stringify(now) === "[false,true]";
    results.push(ok);
    console.log(ok ? "  ok  the Files panel lists the documents beside this one and opens them" : `FAIL  Files panel (${JSON.stringify(items)}, ${read}, ${JSON.stringify(now)})`);
  }
  {
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__folders = {
      "/docs": { folders: ["/docs/notes"], documents: ["/docs/a.rin"] },
      "/docs/notes": { folders: [], documents: ["/docs/notes/c.rin"] },
    }`);
    await openFile("/docs/a.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(100);
    const entries = `[...document.querySelectorAll(".files .outline-item")].map(b => b.textContent.trim() + "@" + b.style.paddingLeft).join(" ")`;
    const closed = await evaluate(entries);
    await evaluate(`document.querySelector(".files .folder").click()`);
    await sleep(100);
    const opened = await evaluate(entries);
    await evaluate(`[...document.querySelectorAll(".files .outline-item")].find(b => b.textContent.includes("c.rin")).click()`);
    await sleep(150);
    const read = await evaluate("__args.read_file?.path");
    const after = await evaluate(entries);
    await evaluate(`document.querySelector(".files .folder").click()`);
    await sleep(100);
    const shut = await evaluate(entries);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); window.__folders = null`);
    const ok = closed === "▸ notes@10px a.rin@10px" && opened === "▾ notes@10px c.rin@24px a.rin@10px"
      && read === "/docs/notes/c.rin" && after === opened && shut === closed;
    results.push(ok);
    console.log(ok ? "  ok  the Files panel opens folders and their documents" : `FAIL  Files folders (${closed} | ${opened} | ${read} | ${after} | ${shut})`);
  }
  {
    // A right click on a document or folder there asks for its menu.
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__folders = { "/docs": { folders: ["/docs/notes"], documents: ["/docs/a.rin"] } }`);
    await openFile("/docs/a.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(100);
    const right = (sel) => evaluate(`(() => {
      const ev = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
      const kept = document.querySelector(${JSON.stringify(sel)}).dispatchEvent(ev);
      return !kept;
    })()`);
    const docPrevented = await right(".files .outline-item:not(.folder)");
    await sleep(50);
    const doc = await evaluate("JSON.stringify(__args.file_menu)");
    await right(".files .folder");
    await sleep(50);
    const folder = await evaluate("JSON.stringify(__args.file_menu)");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); window.__folders = null`);
    const ok = docPrevented && doc === '{"path":"/docs/a.rin","document":true}' && folder === '{"path":"/docs/notes","document":false}';
    results.push(ok);
    console.log(ok ? "  ok  a right click in the Files panel asks for the file's menu" : `FAIL  Files menu (${docPrevented} ${doc} ${folder})`);
  }
  {
    // A long list: the document open is scrolled into sight, once.
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__docs = Array.from({ length: 60 }, (_, i) => "/docs/d" + i + ".rin")`);
    await openFile("/docs/d50.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(200);
    const inSight = () => evaluate(`(() => {
      const nav = document.querySelector("nav.files").getBoundingClientRect();
      const at = document.querySelector("nav.files .current").getBoundingClientRect();
      return at.top >= nav.top && at.bottom <= nav.bottom;
    })()`);
    const shown = await inSight();
    await evaluate(`document.querySelector("nav.files").scrollTop = 0`);
    await evaluate(`window.dispatchEvent(new Event("focus"))`);
    await sleep(200);
    const kept = await evaluate(`document.querySelector("nav.files").scrollTop`);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); window.__docs = null`);
    const ok = shown && kept === 0;
    results.push(ok);
    console.log(ok ? "  ok  the Files panel scrolls to the document open" : `FAIL  Files scroll (${shown} ${kept})`);
  }
  {
    // The Files panel from the keyboard: arrows move and open, Home and End.
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__folders = {
      "/docs": { folders: ["/docs/notes"], documents: ["/docs/a.rin"] },
      "/docs/notes": { folders: [], documents: ["/docs/notes/c.rin"] },
    }`);
    await openFile("/docs/a.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(100);
    const focused = () => evaluate("document.activeElement.textContent.trim()");
    const count = () => evaluate("document.querySelectorAll('.files .outline-item').length");
    // Tab's one stop in the panel is the document open.
    const stops = await evaluate("[...document.querySelectorAll('.files .outline-item')].map(b => b.tabIndex).join()");
    await evaluate(`document.querySelector(".files .folder").focus()`);
    const seen = [stops];
    await key("ArrowRight");
    await sleep(100);
    seen.push(await count());
    await key("ArrowDown");
    seen.push(await focused());
    seen.push(await evaluate("getComputedStyle(document.activeElement).outlineStyle"));
    await key("End");
    seen.push(await focused());
    await key("ArrowUp");
    seen.push(await focused());
    await key("Home");
    seen.push(await focused());
    await key("ArrowLeft");
    await sleep(100);
    seen.push(await count(), await focused());
    const text = await evaluate("wasmBindings.rinee_text()");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); window.__folders = null`);
    const ok = JSON.stringify(seen) === JSON.stringify(["-1,0", 3, "c.rin", "solid", "+ New Document", "a.rin", "▾ notes", 2, "▸ notes"]) && text === "Text";
    results.push(ok);
    console.log(ok ? "  ok  the Files panel moves and opens folders from the keyboard" : `FAIL  Files keys (${JSON.stringify(seen)} ${JSON.stringify(text)})`);
  }
  {
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__folders = {
      "/docs": { folders: ["/docs/notes"], documents: ["/docs/a.rin"] },
      "/docs/notes": { folders: [], documents: ["/docs/notes/c.rin"] },
    }`);
    await openFile("/docs/a.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(100);
    await evaluate(`window.__under = ["/docs/notes/c.rin"]; __listeners["menu"][0]({ payload: "quick_open" })`);
    await sleep(100);
    await key("Enter");
    await sleep(200);
    await evaluate("window.__under = null");
    const shown = await evaluate(`[...document.querySelectorAll(".files .outline-item")].map(b => b.textContent.trim() + (b.classList.contains("current") ? "*" : "")).join(" ")`);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); window.__folders = null`);
    const ok = shown === "▾ notes c.rin* a.rin";
    results.push(ok);
    console.log(ok ? "  ok  the Files panel opens the folders down to the document" : `FAIL  Files reveal (${shown})`);
  }
  {
    await reloadApp({ disk: "Text" });
    await evaluate(`__listeners["menu"][0]({ payload: "replace" })`);
    await sleep(100);
    const fields = await evaluate(`[...document.querySelectorAll(".find-input")].map(i => {
      i.focus();
      return [i.getAttribute("autocorrect"), i.spellcheck, i.getAttribute("autocapitalize")].join("/");
    }).join(" ")`);
    await key("Escape");
    const ok = fields === "off/false/off off/false/off";
    results.push(ok);
    console.log(ok ? "  ok  Find and Replace leave what is typed uncorrected" : `FAIL  find fields (${fields})`);
  }
  {
    await reloadApp({ disk: "Text" });
    await openFile("/docs/draft.rin");
    await type("!");
    await evaluate(`__listeners["menu"][0]({ payload: "rename" })`);
    await sleep(100);
    const picked = await evaluate(`(i => i.value.slice(i.selectionStart, i.selectionEnd))(document.querySelector(".rename-input"))`);
    await type("final");
    await key("Enter");
    await sleep(150);
    const asked = await evaluate("JSON.stringify(__args.rename_document)");
    const status = await evaluate(`document.querySelector(".status-file").textContent`);
    const closed = await evaluate(`!document.querySelector(".rename-input")`);
    await evaluate(`__listeners["menu"][0]({ payload: "rename" })`);
    await sleep(100);
    await evaluate(`document.querySelector(".rename-input").select()`);
    await type("a/b");
    await key("Enter");
    await sleep(150);
    const refused = await evaluate(`document.querySelector(".rename-error")?.textContent`);
    await key("Escape");
    const ok = picked === "draft" && asked === JSON.stringify({ path: "/docs/draft.rin", name: "final.rin" })
      && status === "final.rin • edited" && closed && refused === "“a/b” cannot be a file name.";
    results.push(ok);
    console.log(ok ? "  ok  File › Rename… renames the document, unsaved changes kept" : `FAIL  Rename (${picked} | ${asked} | ${status} | ${closed} | ${refused})`);
  }
  {
    // Rename… from another document's right click in the Files panel
    // renames that one, this window's staying as it is.
    await reloadApp({ disk: "Text" });
    await openFile("/docs/draft.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "rename:/docs/notes.rin" })`);
    await sleep(100);
    const picked = await evaluate(`(i => i.value.slice(i.selectionStart, i.selectionEnd))(document.querySelector(".rename-input"))`);
    await type("ideas");
    await key("Enter");
    await sleep(150);
    const asked = await evaluate("JSON.stringify(__args.rename_file)");
    const own = await evaluate("JSON.stringify(__args.rename_document ?? null)");
    const status = await evaluate(`document.querySelector(".status-file").textContent`);
    const closed = await evaluate(`!document.querySelector(".rename-input")`);
    const ok = picked === "notes" && asked === JSON.stringify({ path: "/docs/notes.rin", name: "ideas.rin" })
      && own === "null" && status === "draft.rin" && closed;
    results.push(ok);
    console.log(ok ? "  ok  Rename… in the Files panel renames another document" : `FAIL  Rename other (${picked} | ${asked} | ${own} | ${status} | ${closed})`);
  }
  for (const answer of ["Cancel", "Don't Save"]) {
    await reloadApp({ disk: "Text", answer });
    await openFile("/docs/a.rin");
    await type("!");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(100);
    await evaluate(`document.querySelector(".files-new").click()`);
    await sleep(200);
    const made = await evaluate("JSON.stringify(__args.create_document ?? null)");
    const read = await evaluate("__args.read_file?.path");
    const naming = await evaluate(`(i => i && i.value.slice(i.selectionStart, i.selectionEnd))(document.querySelector(".rename-input"))`);
    if (naming) await key("Escape");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    const ok = answer === "Cancel"
      ? made === "null" && read === "/docs/a.rin" && naming === null
      : made === JSON.stringify({ dir: "/docs" }) && read === "/docs/Untitled.rin" && naming === "Untitled";
    results.push(ok);
    console.log(ok ? `  ok  New Document in the Files panel, unsaved changes answered ${answer}` : `FAIL  New Document, ${answer} (${made} | ${read} | ${naming})`);
  }
  for (const [answer, want] of [["Cancel", "cancel_quit"], ["Don't Save", "close_window"]]) {
    // Quit closes every window once its changes are resolved; one that
    // keeps them stops the quit, and a restart to update with it.
    await reloadApp({ disk: "Text", answer });
    await openFile("/docs/a.rin");
    await type("!");
    await evaluate("__calls.length = 0");
    await evaluate(`__listeners["menu"][0]({ payload: "quit" })`);
    await sleep(100);
    const made = await evaluate(calls("cancel_quit", "close_window"));
    const ok = made === want;
    results.push(ok);
    console.log(ok ? `  ok  Quit with unsaved changes, answered ${answer}` : `FAIL  Quit, ${answer} (${made})`);
  }
  {
    // A new document saved as Quit closes it: its window tells the
    // backend the file it closes, to reopen after a restart to update.
    await reloadApp({ answer: "Save", savePath: "/docs/new.rin" });
    await type("!");
    await evaluate(`__calls.length = 0; window.__order = []; const inv = __TAURI__.core.invoke; __TAURI__.core.invoke = (cmd, args) => { if (cmd === "set_document" || cmd === "close_window") __order.push(cmd + ":" + (args?.path ?? "-")); return inv(cmd, args); }`);
    await evaluate(`__listeners["menu"][0]({ payload: "quit" })`);
    await sleep(300);
    const closed = await evaluate("JSON.stringify(__args.close_window ?? null)");
    const order = await evaluate("__order.join()");
    const ok = closed === JSON.stringify({ path: "/docs/new.rin" });
    results.push(ok);
    console.log(ok ? "  ok  Quit tells the backend the file a new document was saved as" : `FAIL  Quit after Save of a new document (${closed} | ${order})`);
  }
  {
    // A folder's New Document, from its right click's menu, makes one there.
    await reloadApp({ disk: "Text" });
    await openFile("/docs/a.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "new_in:/docs/notes" })`);
    await sleep(200);
    const made = await evaluate("JSON.stringify(__args.create_document ?? null)");
    const read = await evaluate("__args.read_file?.path");
    const naming = await evaluate(`(i => i && i.value)(document.querySelector(".rename-input"))`);
    if (naming) await key("Escape");
    const ok = made === JSON.stringify({ dir: "/docs/notes" }) && read === "/docs/notes/Untitled.rin" && naming === "Untitled.rin";
    results.push(ok);
    console.log(ok ? "  ok  a folder's New Document makes one in that folder" : `FAIL  folder New Document (${made} | ${read} | ${naming})`);
  }
  {
    await reloadApp({ disk: "budget notes\n\nThe Budget is set." });
    await evaluate(`window.__hits = [
      { path: "/docs/x/b.rin", line: 3, text: "The Budget is set." },
      { path: "/docs/c.rin", line: 1, text: "budget" },
    ]`);
    await openFile("/docs/a.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "find_in_folder" })`);
    await sleep(100);
    await type("budget");
    await sleep(400);
    const asked = await evaluate("JSON.stringify(__args.search_folder)");
    const shown = await evaluate(`[...document.querySelectorAll(".search-hit")].map(b => b.querySelector(".search-place").textContent + (b.classList.contains("picked") ? "*" : "")).join(" ")`);
    await key("Enter");
    await sleep(200);
    const read = await evaluate("__args.read_file?.path");
    const sel = await evaluate("Array.from(wasmBindings.rinee_selection()).join()");
    await evaluate(`__listeners["menu"][0]({ payload: "find_in_folder" })`);
    await sleep(100);
    const fromSelection = await evaluate(`document.querySelector(".quick-input")?.value`);
    await key("Escape");
    await evaluate("wasmBindings.rinee_select(0, 0)");
    await evaluate(`__listeners["menu"][0]({ payload: "find_in_folder" })`);
    await sleep(100);
    const again = await evaluate(`document.querySelector(".quick-input")?.value + " " + document.querySelectorAll(".search-hit").length`);
    await key("Escape");
    await evaluate("window.__hits = null");
    const ok = asked === JSON.stringify({ dir: "/docs", query: "budget" }) && shown === "x/b.rin:3* c.rin:1"
      && read === "/docs/x/b.rin" && sel === "18,24" && fromSelection === "Budget" && again === "Budget 2";
    results.push(ok);
    console.log(ok ? "  ok  Find in Folder lists the lines found and opens one at the text" : `FAIL  Find in Folder (${asked} | ${shown} | ${read} | ${sel} | ${fromSelection} | ${again})`);
  }
  {
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__under =["/docs/a.rin", "/docs/q4/report.rin", "/docs/old/reports.rin", "/docs/plan.rin"]`);
    await openFile("/docs/a.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "quick_open" })`);
    await sleep(100);
    const focused = await evaluate(`document.activeElement?.className`);
    await type("rep");
    await sleep(50);
    const shown = await evaluate(`[...document.querySelectorAll(".quick-item")].map(b => b.textContent + (b.classList.contains("picked") ? "*" : "")).join(" ")`);
    await key("ArrowDown");
    // A screen reader hears the picked document as the arrows move.
    const announced = await evaluate(`(() => { const i = document.querySelector(".quick-input"); const p = document.getElementById(i.getAttribute("aria-activedescendant")); return [i.getAttribute("role"), p?.textContent, p?.getAttribute("aria-selected"), p?.getAttribute("role")].join(","); })()`);
    await key("Enter");
    await sleep(150);
    const read = await evaluate("__args.read_file?.path");
    const closed = await evaluate(`!document.querySelector(".quick")`);
    await evaluate("window.__under = null");
    const ok = focused?.includes("quick-input") && shown === "q4/report.rin* old/reports.rin" && read === "/docs/old/reports.rin" && closed
      && announced === "combobox,old/reports.rin,true,option";
    results.push(ok);
    console.log(ok ? "  ok  Quick Open finds a document by name and opens it" : `FAIL  Quick Open (${focused} | ${shown} | ${read} | ${closed} | ${announced})`);
  }
  {
    await reloadApp();
    await load("Old notes", 0);
    await evaluate(`__listeners["menu"][0]({ payload: "new_from:proposal" })`);
    await sleep(200);
    const text = await evaluate("wasmBindings.rinee_text()");
    const title = await evaluate("__args.set_title?.title ?? \"\"");
    const ok = text.startsWith("---\ntitle: Proposal title") && title === "Untitled — rinee";
    results.push(ok);
    console.log(ok ? "  ok  File > New from Template starts an untitled document" : `FAIL  new from template (${title}, ${text.slice(0, 40)})`);
  }

  {
    await reloadApp();
    await load("# A\n\na\n\n# B\n\nb\n\n# C\n\nc", 0);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_outline" })`);
    await sleep(100);
    // Drags entry `from` with the mouse over `to` ("end": below the last),
    // then lets go; returns whether the drop place was shown.
    const drag = async (from, to) => {
      const centre = (sel) => evaluate(`(() => {
        const el = ${JSON.stringify(sel)} === "end" ? document.querySelector('.outline-end')
          : [...document.querySelectorAll('.outline-item')].find(i => i.textContent.endsWith(${JSON.stringify(sel)}));
        const r = el.getBoundingClientRect();
        return [r.left + r.width / 2, r.top + Math.min(r.height / 2, 8)];
      })()`);
      const [x0, y0] = await centre(from);
      const [x1, y1] = await centre(to);
      const mouse = (type, x, y) => send("Input.dispatchMouseEvent", { type, x, y, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount: 1 });
      await mouse("mousePressed", x0, y0);
      for (let k = 1; k <= 5; k++) await mouse("mouseMoved", x0 + (x1 - x0) * k / 5, y0 + (y1 - y0) * k / 5);
      await sleep(30);
      const marked = await evaluate("!!document.querySelector('.outline .drop-before')");
      await mouse("mouseReleased", x1, y1);
      return marked;
    };
    const marked = await drag("C", "A");
    await sleep(50);
    const up = await evaluate("wasmBindings.rinee_text()");
    await drag("C", "end");
    await sleep(50);
    const end = await evaluate("wasmBindings.rinee_text()");
    const order = await evaluate("[...document.querySelectorAll('.outline-item')].map(i => i.textContent.slice(-1)).join('')");
    // A press and release without moving is still a click: it goes there.
    const [cx, cy] = await evaluate("(() => { const r = [...document.querySelectorAll('.outline-item')][1].getBoundingClientRect(); return [r.left + 20, r.top + 8]; })()");
    for (const type of ["mousePressed", "mouseReleased"]) await send("Input.dispatchMouseEvent", { type, x: cx, y: cy, button: "left", clickCount: 1 });
    await sleep(50);
    const current = await evaluate("document.querySelector('.outline-item.current')?.textContent.slice(-1)");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_outline" })`);
    const ok = marked && up === "# C\n\nc\n\n# A\n\na\n\n# B\n\nb" && end === "# A\n\na\n\n# B\n\nb\n\n# C\n\nc" && order === "ABC" && current === "B";
    results.push(ok);
    console.log(ok ? "  ok  dragging outline entries reorders sections" : `FAIL  outline drag (${marked} ${JSON.stringify(up)} ${JSON.stringify(end)} ${order} ${current})`);
  }
  {
    // A sidebar's edge: dragged, arrowed and double-clicked, its width remembered.
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_outline" })`);
    await sleep(100);
    const width = () => evaluate("Math.round(document.querySelector('nav.outline').getBoundingClientRect().width)");
    const [ex, ey] = await evaluate("(() => { const r = document.querySelector('.sidebar-edge').getBoundingClientRect(); return [r.left + r.width / 2, r.top + 100]; })()");
    const mouse = (type, x, clickCount = 1) => send("Input.dispatchMouseEvent", { type, x, y: ey, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount });
    const w0 = await width();
    await mouse("mousePressed", ex);
    for (let k = 1; k <= 4; k++) await mouse("mouseMoved", ex + 15 * k);
    await mouse("mouseReleased", ex + 60);
    await sleep(50);
    const dragged = await width();
    const saved = await evaluate("localStorage.getItem('rinee.outline.width')");
    await evaluate("document.querySelector('.sidebar-edge').focus()");
    await key("ArrowLeft");
    await sleep(50);
    const arrowed = await width();
    await mouse("mousePressed", ex + 44, 2);
    await mouse("mouseReleased", ex + 44, 2);
    await sleep(50);
    const reset = await width();
    // Never narrower than it can show its entries.
    await mouse("mousePressed", ex);
    await mouse("mouseMoved", ex - 100);
    await mouse("mouseReleased", ex - 100);
    await sleep(50);
    const narrowest = await width();
    // Dragged on, to the window's edge, it is dimmed, then hidden, and
    // opens again at the width it had.
    const edgeX = await evaluate("(r => r.left + r.width / 2)(document.querySelector('.sidebar-edge').getBoundingClientRect())");
    await mouse("mousePressed", edgeX);
    await mouse("mouseMoved", 10);
    await sleep(30);
    const dimmed = await evaluate("getComputedStyle(document.querySelector('nav.outline')).opacity");
    await mouse("mouseReleased", 10);
    await sleep(50);
    const hidden = await evaluate("!document.querySelector('nav.outline') && localStorage.getItem('rinee.outline')");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_outline" })`);
    await sleep(50);
    const reopened = await width();
    await evaluate("localStorage.removeItem('rinee.outline.width')");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_outline" })`);
    const ok = w0 === 240 && dragged === 300 && saved === "300" && arrowed === 284 && reset === 240 && narrowest === 160
      && dimmed === "0.4" && hidden === "0" && reopened === 160;
    results.push(ok);
    console.log(ok ? "  ok  a sidebar's edge drags to another width, remembered, or hides it" : `FAIL  sidebar width (${[w0, dragged, saved, arrowed, reset, narrowest, dimmed, hidden, reopened]})`);
  }
  {
    // The Sources pane lists the declared sources; the search narrows them,
    // and one clicked opens to be edited, its Show selecting its declaration.
    await reloadApp();
    await load("@source(knuth, type=book, title=\"The TeXbook\", year=1984)\n@source(lamport, type=book, title=\"LaTeX\")\n\nSee @cite(knuth).\n\n@references()", 0);
    await evaluate("document.querySelector('.status-sources').click()");
    await sleep(100);
    const items = () => evaluate("[...document.querySelectorAll('.source-item')].map(i => i.textContent).join(' / ')");
    const listed = await items();
    const remembered = await evaluate("localStorage.getItem('rinee.sources')");
    await evaluate(`(i => { i.value = "lat"; i.dispatchEvent(new Event("input", { bubbles: true })); })(document.querySelector(".sources-search"))`);
    await sleep(50);
    const searched = await items();
    await evaluate("document.querySelector('.source-item').click()");
    await sleep(50);
    const opened = await evaluate("document.querySelector('.source-text')?.value");
    await evaluate("document.querySelector('.source-goto').click()");
    await sleep(50);
    const sel = await evaluate("Array.from(wasmBindings.rinee_selection()).join()");
    await evaluate("document.querySelector('.status-sources').click()");
    const ok = listed === "knuthThe TeXbook, 1984. / lamportnot citedLaTeX." && remembered === "1"
      && searched === "lamportnot citedLaTeX." && opened === "@source(lamport, type=book, title=\"LaTeX\")" && sel === "58,100";
    results.push(ok);
    console.log(ok ? "  ok  the Sources pane lists, searches and goes to sources" : `FAIL  sources panel (${JSON.stringify([listed, remembered, searched, opened, sel])})`);
  }
  {
    // The Sources pane edits, adds and removes declarations, each one
    // undoable edit that keeps the caret where it was.
    await reloadApp();
    const doc = "@source(a, type=book, title=\"A\")\n\nSee @cite(a) and more.";
    await load(doc);
    await evaluate("document.querySelector('.status-sources').click()");
    await sleep(100);
    const text = () => evaluate("wasmBindings.rinee_text()");
    const write = (t) => evaluate(`(a => { a.value = ${JSON.stringify(t)}; a.dispatchEvent(new Event("input", { bubbles: true })); })(document.querySelector(".source-text"))`);
    const click = async (sel, i = 0) => { await evaluate(`document.querySelectorAll(${JSON.stringify(sel)})[${i}].click()`); await sleep(50); };
    await click(".source-item");
    await write("@source(a, type=book, title=\"Alpha\")");
    await click(".source-save");
    const edited = await text();
    const caret = await evaluate("Array.from(wasmBindings.rinee_selection()).join()");
    await click(".sources-add");
    const template = await evaluate("(a => [a.value, a.selectionStart, a.selectionEnd].join())(document.querySelector('.source-text'))");
    await write("@source(b, type=novel, title=\"B\")");
    await key("Enter", { cmd: true });
    await sleep(50);
    const added = await text();
    const errors = await evaluate("[...document.querySelectorAll('.source-errors li')].map(li => li.textContent).join()");
    await click(".source-item", 1);
    await click(".source-remove");
    const removed = await text();
    await evaluate(`__listeners["menu"][0]({ payload: "undo" })`);
    await sleep(50);
    const undone = await text();
    await evaluate("document.querySelector('.status-sources').click()");
    const alpha = "@source(a, type=book, title=\"Alpha\")";
    const b = "@source(b, type=novel, title=\"B\")";
    const ok = edited === `${alpha}\n\nSee @cite(a) and more.` && caret === `${doc.length + 4},${doc.length + 4}`
      && template === "@source(id, type=book, title=\"\"),8,10"
      && added === `${alpha}\n${b}\n\nSee @cite(a) and more.` && errors === "`novel` isn't a type of work"
      && removed === edited && undone === added;
    results.push(ok);
    console.log(ok ? "  ok  the Sources pane edits, adds and removes sources" : `FAIL  sources editing (${JSON.stringify([edited, caret, template, added, errors, removed, undone])})`);
  }
  {
    // In a narrow window the sidebars give way, the document keeping room.
    await reloadApp();
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); __listeners["menu"][0]({ payload: "toggle_outline" })`);
    await send("Emulation.setDeviceMetricsOverride", { width: 700, height: 600, deviceScaleFactor: 1, mobile: false });
    await sleep(100);
    const widths = await evaluate("[...document.querySelectorAll('nav.outline, .scroller')].map(e => Math.round(e.getBoundingClientRect().width)).join() + ':' + (document.documentElement.scrollWidth <= 700)");
    // Its edge dragged goes on from the width shown, not the one it would have.
    const [ex, ey] = await evaluate("(r => [r.left + r.width / 2, r.top + 100])(document.querySelector('.sidebar-edge').getBoundingClientRect())");
    const mouse = (type, x) => send("Input.dispatchMouseEvent", { type, x, y: ey, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount: 1 });
    await mouse("mousePressed", ex);
    await mouse("mouseMoved", ex - 20);
    const dragged = await evaluate("Math.round(document.querySelector('nav.files').getBoundingClientRect().width)");
    await mouse("mouseReleased", ex - 20);
    await evaluate("localStorage.removeItem('rinee.files.width')");
    await send("Emulation.clearDeviceMetricsOverride", {});
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); __listeners["menu"][0]({ payload: "toggle_outline" })`);
    const ok = widths === "210,210,280:true" && dragged === 190;
    results.push(ok);
    console.log(ok ? "  ok  in a narrow window the sidebars give way to the document" : `FAIL  narrow window (${widths} ${dragged})`);
  }
  {
    // The status bar's button shows and hides the Files sidebar, its state told.
    const state = () => evaluate("JSON.stringify([!!document.querySelector('nav.files'), document.querySelector('.status-sidebar').getAttribute('aria-pressed')])");
    const before = await state();
    await evaluate("document.querySelector('.status-sidebar').click()");
    await sleep(50);
    const shown = await state();
    const remembered = await evaluate("localStorage.getItem('rinee.files')");
    const ticked = await evaluate("JSON.stringify(__args.set_menu_checked)");
    await evaluate("document.querySelector('.status-sidebar').click()");
    await sleep(50);
    const hidden = await state();
    const ok = before === '[false,"false"]' && shown === '[true,"true"]' && remembered === "1" && hidden === '[false,"false"]'
      && ticked === '{"id":"toggle_files","checked":true}';
    results.push(ok);
    console.log(ok ? "  ok  the status bar's button shows and hides the Files sidebar" : `FAIL  sidebar button (${[before, shown, remembered, hidden, ticked]})`);
  }
  {
    // The button at the status bar's other end shows and hides the Sources
    // pane, closed at first, its state told and remembered; no menu ticks it.
    await evaluate("localStorage.removeItem('rinee.sources')");
    await reloadApp();
    await load("One two.", 3);
    const state = () => evaluate("JSON.stringify([!!document.querySelector('.sources'), document.querySelector('.status-sources').getAttribute('aria-pressed')])");
    const before = await state();
    const last = await evaluate("(f => f.lastElementChild.classList.contains('status-sources'))(document.querySelector('footer.status'))");
    await evaluate("__args.set_menu_checked = null; document.querySelector('.status-sources').click()");
    await sleep(50);
    const shown = await state();
    const remembered = await evaluate("localStorage.getItem('rinee.sources')");
    await reloadApp();
    const reopened = await state();
    await evaluate("document.querySelector('.status-sources').click()");
    await sleep(50);
    const hidden = await state();
    const ticked = await evaluate("JSON.stringify(__args.set_menu_checked)");
    const ok = before === '[false,"false"]' && last && shown === '[true,"true"]' && remembered === "1"
      && reopened === '[true,"true"]' && hidden === '[false,"false"]' && !ticked.includes("sources");
    results.push(ok);
    console.log(ok ? "  ok  the status bar's right button shows and hides the Sources pane" : `FAIL  sources button (${[before, last, shown, remembered, reopened, hidden, ticked]})`);
  }
  {
    // The Sources pane's edge: dragged left it widens, right it narrows,
    // never past half the window, and near the window's right edge it
    // closes, to open again at its width before. A narrower window narrows
    // it. The document keeps its text, selection and scroll throughout.
    await evaluate("localStorage.removeItem('rinee.sources'); localStorage.removeItem('rinee.sources.width')");
    await reloadApp();
    const paras = Array.from({ length: 80 }, (_, i) => `Paragraph ${i + 1}.`).join("\n\n");
    await load(paras, 0);
    const at = paras.indexOf("Paragraph 40.");
    await evaluate(`wasmBindings.rinee_select(${at}, ${at + 9})`);
    await evaluate("document.querySelector('.editor').parentElement.scrollTop = 600");
    await sleep(50);
    const editorState = () => evaluate(`JSON.stringify([wasmBindings.rinee_text().length, Array.from(wasmBindings.rinee_selection()).join(),
      document.querySelector('.editor').parentElement.scrollTop, document.querySelector('.status-file').textContent.includes('edited')])`);
    const before = await editorState();
    const width = () => evaluate("document.querySelector('.sources') ? Math.round(document.querySelector('.sources').getBoundingClientRect().width) : 0");
    const half = await evaluate("Math.floor(innerWidth / 2)");
    const drag = async (to) => {
      const [x, y] = await evaluate("(r => [r.left + r.width / 2, r.top + 100])(document.querySelector('.sources').previousElementSibling.getBoundingClientRect())");
      const target = typeof to === "function" ? to(x) : x + to;
      const mouse = (type, mx) => send("Input.dispatchMouseEvent", { type, x: mx, y, button: "left", buttons: type === "mouseReleased" ? 0 : 1, clickCount: 1 });
      await mouse("mousePressed", x);
      await sleep(30);
      await mouse("mouseMoved", (x + target) / 2);
      await mouse("mouseMoved", target);
      await sleep(30);
      const during = [await width(), await evaluate("document.querySelector('.app').classList.contains('collapsing')")];
      await mouse("mouseReleased", target);
      await sleep(50);
      return during;
    };
    await evaluate("document.querySelector('.status-sources').click()");
    await sleep(50);
    const opened = await width();
    await drag(-100);
    const wider = await width();
    await drag(60);
    const narrower = await width();
    const [dragging] = await drag(-2000);
    const widest = await width();
    await send("Emulation.setDeviceMetricsOverride", { width: 700, height: 600, deviceScaleFactor: 1, mobile: false });
    await sleep(100);
    const small = await width();
    const fits = await evaluate("document.documentElement.scrollWidth <= 700 && document.querySelector('.sources').scrollWidth <= document.querySelector('.sources').clientWidth");
    await send("Emulation.clearDeviceMetricsOverride", {});
    await sleep(100);
    const [nearEdge, dimmed] = await drag(() => half * 2 - 30);
    const closed = await evaluate("JSON.stringify([!!document.querySelector('.sources'), document.querySelector('.status-sources').getAttribute('aria-pressed')])");
    await evaluate("document.querySelector('.status-sources').click()");
    await sleep(50);
    const reopened = await width();
    const after = await editorState();
    await evaluate("document.querySelector('.status-sources').click(); localStorage.removeItem('rinee.sources.width')");
    const ok = opened === 280 && wider === 380 && narrower === 320 && dragging === half && widest === half
      && small === 350 && fits && nearEdge === 160 && dimmed && closed === '[false,"false"]' && reopened === half
      && before === after && JSON.parse(after)[2] === 600 && !JSON.parse(after)[3];
    results.push(ok);
    console.log(ok ? "  ok  the Sources pane resizes up to half the window and closes near the edge" : `FAIL  sources resize (${JSON.stringify([opened, wider, narrower, dragging, half, widest, small, fits, nearEdge, dimmed, closed, reopened, before, after])})`);
  }
  {
    // A right click in the document asks for its own menu, in place of the
    // browser's, and changes nothing.
    await reloadApp();
    await load("See @cite(a) here.", 4);
    const [x, y] = await evaluate("(r => [r.left + 20, r.top + r.height / 2])(document.querySelector('.editor .b').getBoundingClientRect())");
    await evaluate("__calls.length = 0; window.__menuPrevented = null; document.addEventListener('contextmenu', e => { window.__menuPrevented = e.defaultPrevented; }, { once: true })");
    await send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "right", buttons: 2, clickCount: 1 });
    await sleep(30);
    await send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "right", buttons: 0, clickCount: 1 });
    await sleep(50);
    const asked = await evaluate(calls("editor_menu"));
    const prevented = await evaluate("window.__menuPrevented");
    const text = await evaluate("wasmBindings.rinee_text()");
    const ok = asked === "editor_menu" && prevented === true && text === "See @cite(a) here.";
    results.push(ok);
    console.log(ok ? "  ok  a right click in the document shows its own menu" : `FAIL  editor menu (${JSON.stringify([asked, prevented, text])})`);
  }
  {
    // Its Add Source… opens the Sources pane, closed or open, at a new
    // declaration with the id selected, to be typed over and saved.
    await evaluate("localStorage.removeItem('rinee.sources')");
    await reloadApp();
    const doc = "@source(a, type=book, title=\"A\")\n\nSee @cite(a) and more.";
    await load(doc, doc.length);
    const addSource = () => evaluate(`__listeners["menu"][0]({ payload: "add_source" })`);
    const form = () => evaluate(`(a => a ? JSON.stringify([document.activeElement === a, a.value, a.selectionStart, a.selectionEnd,
      document.querySelectorAll('.source-form').length]) : "none")(document.querySelector('.source-text'))`);
    const closed = await evaluate("!!document.querySelector('.sources')");
    await addSource();
    await sleep(100);
    const fromClosed = await form();
    await type("smith");
    await key("Enter", { cmd: true });
    await sleep(50);
    const saved = await evaluate("wasmBindings.rinee_text()");
    // Open, and another source being edited: the new one takes its place.
    await evaluate("document.querySelector('.source-item').click()");
    await sleep(50);
    await addSource();
    await sleep(100);
    const fromOpen = await form();
    await key("Escape");
    await sleep(50);
    const back = await evaluate("document.activeElement === document.querySelector('.editor')");
    await evaluate("document.querySelector('.status-sources').click()");
    const fresh = JSON.stringify([true, '@source(id, type=book, title="")', 8, 10, 1]);
    const ok = !closed && fromClosed === fresh && fromOpen === fresh
      && saved === "@source(a, type=book, title=\"A\")\n@source(smith, type=book, title=\"\")\n\nSee @cite(a) and more." && back;
    results.push(ok);
    console.log(ok ? "  ok  Add Source… opens the Sources pane at a new source" : `FAIL  add source (${JSON.stringify([closed, fromClosed, saved, fromOpen, back])})`);
  }

  console.log("help");
  {
    await reloadApp();
    await evaluate(`__listeners["menu"][0]({ payload: "help_guide" })`);
    await sleep(200);
    const text = await evaluate("wasmBindings.rinee_text()");
    const title = await evaluate("__args.set_title?.title ?? \"\"");
    const shown = await evaluate("document.querySelector('.editor').textContent.includes('Task time in seconds')");
    const ok = text.startsWith("---\ntitle: Rin guide") && shown && title === "Untitled — rinee";
    results.push(ok);
    console.log(ok ? "  ok  Help > Rin Guide opens the guide, unsaved and unchanged" : `FAIL  guide (${title}, ${shown}, ${text.slice(0, 40)})`);
    if (process.env.GUIDE_SHOT) {
      const shot = await send("Page.captureScreenshot", { format: "png" });
      writeFileSync(process.env.GUIDE_SHOT, Buffer.from(shot.data, "base64"));
    }
  }
  {
    await evaluate(`__listeners["menu"][0]({ payload: "help_docs" })`);
    await sleep(50);
    const opened = await evaluate("__args.open_url");
    const ok = opened === "https://w3lt.github.io/rinee/docs/";
    results.push(ok);
    console.log(ok ? "  ok  Help > Documentation opens the docs in the browser" : `FAIL  documentation (${opened})`);
  }

  {
    // Jumping to the start or end reveals that block's syntax, and the
    // view must still follow the caret there. (WebKit lost it; Chrome kept
    // it even then.)
    await reloadApp();
    const paras = Array.from({ length: 80 }, (_, i) => `Paragraph ${i + 1}.`).join("\n\n");
    const doc = `# Title\n\n${paras}\n\nThe **end**.`;
    const visible = `(() => {
      const r = getSelection().getRangeAt(0).getBoundingClientRect();
      const v = document.querySelector('.editor').parentElement.getBoundingClientRect();
      return r.top >= v.top && r.bottom <= v.bottom;
    })()`;
    const scroller = "document.querySelector('.editor').parentElement";
    await load(doc, doc.length);
    await evaluate(`${scroller}.scrollTop = ${scroller}.scrollHeight`);
    await key("ArrowUp", { cmd: true, commands: ["MoveToBeginningOfDocument"] });
    await sleep(100);
    const top = await evaluate(visible);
    // In the heading's text, its marks hidden.
    const atStart = (await state()).sel[0] <= 2;
    await evaluate(`${scroller}.scrollTop = 0`);
    await key("ArrowDown", { cmd: true, commands: ["MoveToEndOfDocument"] });
    await sleep(100);
    const bottom = await evaluate(visible);
    const ok = top && bottom && atStart;
    results.push(ok);
    console.log(ok ? "  ok  the view follows the caret to the start and end" : `FAIL  view follows caret (start ${atStart}: ${top}, end: ${bottom})`);
  }

  {
    // Typing in a callout at the end keeps the view where it is, though
    // the callout is drawn again with its figures. (WebKit, laying out a
    // figure's container, scrolled the view up: #130.)
    await reloadApp();
    const paras = Array.from({ length: 40 }, (_, i) => `Paragraph ${i + 1}.`).join("\n\n");
    const doc = `${paras}\n\n@callout(note)\n@title(Problem)\nOne.\n\n@img("shown.png", width="60%")\n\nTwo.\n@end(callout)`;
    const scroller = "document.querySelector('.editor').parentElement";
    await load(doc, Buffer.byteLength(doc) - "\n@end(callout)".length);
    await sleep(100);
    await evaluate(`${scroller}.scrollTop = ${scroller}.scrollHeight`);
    const before = await evaluate(`${scroller}.scrollTop`);
    await type("x");
    const after = await evaluate(`${scroller}.scrollTop`);
    const typed = (await state()).text.endsWith("Two.x\n@end(callout)");
    const ok = typed && before > 0 && after === before;
    results.push(ok);
    console.log(ok ? "  ok  typing at the end keeps the view where it is" : `FAIL  view kept at the end (typed ${typed}, scrollTop ${before} -> ${after})`);
  }

  console.log("auto save");
  {
    await reloadApp({ disk: "draft" });
    await openFile("/docs/auto.rin");
    await evaluate("wasmBindings.rinee_select(5, 5)");
    await type("!");
    await sleep(2600);
    const before = await evaluate("__calls.filter(c => c === 'write_file').length");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_auto_save" })`);
    await type("?");
    await sleep(2600);
    const a = await evaluate("__args.write_file");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_auto_save" })`);
    const ok = before === 0 && a?.path === "/docs/auto.rin" && a.text === "draft!?";
    results.push(ok);
    console.log(ok ? "  ok  auto save saves a document after a pause, only when on" : `FAIL  auto save (${before}, ${JSON.stringify(a)})`);
  }
  {
    await reloadApp({ disk: "draft", writeError: true });
    await openFile("/docs/auto.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_auto_save" })`);
    await evaluate("wasmBindings.rinee_select(5, 5)");
    await type("!");
    await sleep(2600);
    await type("?");
    await sleep(2600);
    const writes = await evaluate("__calls.filter(c => c === 'write_file').length");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_auto_save" })`);
    const ok = writes === 1;
    results.push(ok);
    console.log(ok ? "  ok  a failed auto save does not retry after every pause" : `FAIL  auto save after failure (${writes} writes)`);
  }

  console.log("recent documents");
  {
    await reloadApp({ disk: "text" });
    await openFile("/docs/a.rin");
    const opened = await evaluate("__args.add_recent?.path");
    await evaluate(`__listeners["menu"][0]({ payload: "save_as" })`);
    await sleep(150);
    const saved = await evaluate("__args.add_recent?.path");
    const ok = opened === "/docs/a.rin" && saved === "/docs/report.rin";
    results.push(ok);
    console.log(ok ? "  ok  opened and saved documents are remembered" : `FAIL  opened and saved documents are remembered (${opened}, ${saved})`);
  }

  console.log("updates");
  {
    // The Check for Updates window: this page, in the window labelled "updates".
    const view = (revision, status, extra = {}) => ({ revision, appName: "Rinee", version: "0.3.0", includeDev: false, lastChecked: null, status, notice: null, ...extra });
    const offer = { version: "0.3.1", notesUrl: "https://github.com/w3lt/rinee/releases/tag/v0.3.1" };
    await evaluate(`sessionStorage.clear(); sessionStorage.setItem("label", '"updates"'); sessionStorage.setItem("update", ${JSON.stringify(JSON.stringify(view(1, { kind: "upToDate" })))})`);
    await send("Page.reload");
    for (let i = 0; i < 100 && !(await evaluate("!!document.querySelector('.updates-actions')").catch(() => false)); i++) await sleep(100);
    const shown = () => evaluate(`[".updates-running", ".updates-status", ".updates-actions"].map(s => document.querySelector(s)?.textContent).join(" | ")`);
    const send_ = (v) => evaluate(`__listeners.update.forEach(f => f({ payload: ${JSON.stringify(v)} }))`);
    const check = async (name, want) => {
      const got = await shown();
      results.push(got === want);
      console.log(got === want ? `  ok  ${name}` : `FAIL  ${name}: ${got}`);
    };
    await check("the window shows the running version and the state", "Rinee 0.3.0 | Rinee is up to date. | Refresh");
    await send_(view(2, { kind: "available", offer }, { lastChecked: new Date(2026, 11, 7, 14, 5).getTime() }));
    await sleep(50);
    await check("an available update offers Download and its notes", "Rinee 0.3.0 · checked 14:05 | Rinee 0.3.1 is available. Release notes ↗ | RefreshDownload");
    await send_(view(1, { kind: "upToDate" }));
    await sleep(50);
    await check("an older state arriving late is ignored", "Rinee 0.3.0 · checked 14:05 | Rinee 0.3.1 is available. Release notes ↗ | RefreshDownload");
    await evaluate(`__calls.length = 0; document.querySelector(".updates-notes").click(); document.querySelector(".updates-actions .default").click(); document.querySelector(".updates-dev input").click()`);
    await sleep(50);
    const asked = await evaluate(`${calls("open_release_notes", "download_update", "set_include_dev")} + " " + JSON.stringify(__args.set_include_dev)`);
    results.push(asked === `open_release_notes,download_update,set_include_dev {"include":true}`);
    console.log(results.at(-1) ? "  ok  the window's buttons ask the backend" : `FAIL  the window's buttons: ${asked}`);
    await send_(view(3, { kind: "downloading", offer, percent: 42 }));
    await sleep(50);
    const refresh = await evaluate(`document.querySelector(".updates-actions button").disabled`);
    await check("a download shows its progress", "Rinee 0.3.0 | Downloading Rinee 0.3.1… 42% Release notes ↗ | Refresh");
    results.push(refresh);
    console.log(refresh ? "  ok  Refresh waits for the download" : "FAIL  Refresh is enabled during a download");
    await send_(view(4, { kind: "ready", offer }));
    await sleep(50);
    await check("a ready update offers Restart to Update", "Rinee 0.3.0 | Rinee 0.3.1 is ready. Release notes ↗ | RefreshRestart to Update");
    await send_(view(5, { kind: "failed", error: "Cannot reach GitHub", offer: null }));
    await sleep(50);
    await check("a failed check says why", "Rinee 0.3.0 | Cannot reach GitHub | Refresh");
    await send_(view(6, { kind: "failed", error: "Download failed", offer }));
    await sleep(50);
    await check("a failed download offers Download again", "Rinee 0.3.0 | Download failed Release notes ↗ | RefreshDownload");
    // At the window's own size, a long error leaves the buttons in sight.
    await send("Emulation.setDeviceMetricsOverride", { width: 440, height: 190, deviceScaleFactor: 1, mobile: false });
    const long = "error sending request for url (https://github.com/w3lt/rinee/releases/download/v0.3.1/rinee-aarch64-apple-darwin.app.tar.gz): client error (Connect): tcp connect error: Network is unreachable (os error 51)";
    await send_(view(7, { kind: "failed", error: long, offer }));
    await sleep(100);
    const bottom = await evaluate(`Math.max(...[...document.querySelectorAll(".updates-actions button")].map(b => b.getBoundingClientRect().bottom))`);
    await send("Emulation.clearDeviceMetricsOverride");
    results.push(bottom <= 190);
    console.log(bottom <= 190 ? "  ok  a long error leaves the window's buttons in sight" : `FAIL  a long error pushes the buttons out of the window (bottom ${bottom})`);
    await reloadApp();
  }
  {
    // Every document window shows the same notice; closing it closes it
    // in all, which the backend does.
    const view = (revision, notice) => ({ revision, appName: "Rinee", version: "0.3.0", includeDev: false, lastChecked: null, status: { kind: "upToDate" }, notice });
    await reloadApp({ update: view(1, { kind: "available", version: "0.3.1" }) });
    const notice = () => evaluate(`document.querySelector(".update-notice")?.textContent ?? "none"`);
    const check = async (name, want) => {
      const got = await notice();
      results.push(got === want);
      console.log(got === want ? `  ok  ${name}` : `FAIL  ${name}: ${got}`);
    };
    await check("a document window says an update is available", "A new version of Rinee is available (0.3.1)Download×");
    await evaluate(`__calls.length = 0; document.querySelector(".update-notice .default").click(); document.querySelector(".update-notice-close").click()`);
    await sleep(50);
    const asked = await evaluate(calls("download_update", "dismiss_update_notice"));
    results.push(asked === "download_update,dismiss_update_notice");
    console.log(results.at(-1) ? "  ok  the notice's Download and close ask the backend" : `FAIL  the notice's buttons: ${asked}`);
    const send_ = (v) => evaluate(`__listeners.update.forEach(f => f({ payload: ${JSON.stringify(v)} }))`);
    await send_(view(2, { kind: "ready", version: "0.3.1" }));
    await sleep(50);
    await check("a ready update offers Restart to Update", "Rinee 0.3.1 is readyRestart to Update×");
    await evaluate(`__calls.length = 0; document.querySelector(".update-notice .default").click()`);
    await sleep(50);
    results.push((await evaluate(calls("restart_to_update"))) === "restart_to_update");
    console.log(results.at(-1) ? "  ok  Restart to Update asks the backend" : "FAIL  Restart to Update");
    await send_(view(3, { kind: "downloadFailed", error: "Cannot reach GitHub" }));
    await sleep(50);
    await check("a failed download says why", "Cannot reach GitHub×");
    await send_(view(4, null));
    await sleep(50);
    await check("a closed notice goes", "none");
    await reloadApp();
  }

  if (process.env.SCREENSHOT) {
    const sample = `---\ntitle: Benchmark\n---\n# Summary\n\nOur add-in was {green}**fastest**{/} on 4 of 5 tasks (see @ref(tbl-speed)), with ==no corruption==.\n\n@callout(tip)\n@title(Recommendation)\nShip it to the pilot group.\n@end(callout)\n\n@table(caption="Task time", align=[left, right, right]) {#tbl-speed}\n@header(Tool; Word; Excel)\n@row(Ours; {bg:#d4f7d4}1.2s{/}; 0.9s)\n@row(Other; 2.8s; 1.4s)\n@end(table)\n\nInline $x^2$ and code \`fn()\`, a [link](https://x.y).\n\n- [x] Word\n- [ ] Excel\n\n1. one\n2. two\n\n> A quote.\n\n@code(rust)\nfn main() {}\n@end(code)\n\n---\n\nEnd.`;
    await load(sample, sample.indexOf("fastest") + 2);
    await sleep(200);
    const shot = await send("Page.captureScreenshot", { format: "png" });
    writeFileSync(process.env.SCREENSHOT, Buffer.from(shot.data, "base64"));
    console.log(`screenshot: ${process.env.SCREENSHOT}`);
  }
} finally {
  ws.close();
  chrome.kill();
  served?.close();
  await sleep(200);
  rmSync(profile, { recursive: true, force: true });
}

const failed = results.filter((r) => !r).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
