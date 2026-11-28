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
// the sample), PERF (time typing in a long document; see below).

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
const PORT = 9300 + Math.floor(Math.random() * 500);

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const profile = mkdtempSync(join(tmpdir(), "rinee-e2e-"));
const chrome = spawn(
  CHROME,
  [
    "--headless=new",
    `--remote-debugging-port=${PORT}`,
    `--user-data-dir=${profile}`,
    "--no-first-run",
    "--window-size=1100,900",
    // CI runners lack the user namespaces Chrome's sandbox needs.
    ...(process.env.CI ? ["--no-sandbox"] : []),
    "about:blank",
  ],
  { stdio: "ignore" },
);

async function connect() {
  for (let i = 0; i < 100; i++) {
    try {
      const res = await fetch(`http://127.0.0.1:${PORT}/json/list`);
      const pages = await res.json();
      const page = pages.find((p) => p.type === "page");
      if (page) return page.webSocketDebuggerUrl;
    } catch {}
    await sleep(100);
  }
  throw new Error("Chrome did not start");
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
  if (process.env.PERF) {
    const big = Array.from({ length: Number(process.env.PERF) }, (_, i) => `## Part ${i}\n\nParagraph ${i} with **bold**, $x^${i}$ and a [link](u).`).join("\n\n");
    let t = Date.now();
    await load(big, big.indexOf("Paragraph 1000") + 5);
    const loadMs = Date.now() - t;
    const times = [];
    for (let i = 0; i < 20; i++) {
      t = performance.now();
      await send("Input.insertText", { text: "x" });
      await evaluate("new Promise(r => requestAnimationFrame(() => r()))");
      times.push(performance.now() - t);
    }
    times.sort((a, b) => a - b);
    console.log(`PERF load ${loadMs}ms, keystroke median ${times[10].toFixed(1)}ms, max ${times[19].toFixed(1)}ms`);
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
  await test("⌘U underlines the selection", "a |word| b", () => key("u", { cmd: true }), "a <u>|word|</u> b");
  await test("⌘U again takes the underline off", "a <u>|word|</u> b", () => key("u", { cmd: true }), "a |word| b");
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

  console.log("enter");
  await test("enter makes a paragraph", "one|", () => key("Enter"), "one\n\n|");
  await test("enter then type", "one|", async () => { await key("Enter"); await type("two"); }, "one\n\ntwo|");
  await test("enter continues a list", "- a|", async () => { await key("Enter"); await type("b"); }, "- a\n- b|");
  await test("enter ends an empty item", "- a\n- |", () => key("Enter"), "- a\n|");
  await test("enter numbers items", "1. a|", async () => { await key("Enter"); await type("b"); }, "1. a\n2. b|");
  await test("shift+enter breaks a line", "a|", () => key("Enter", { shift: true }), "a\\\n|");
  await test("shift+enter in a table cell breaks its line with <br>", "| a |\n|---|\n| x‸ |", () => key("Enter", { shift: true }), "| a |\n|---|\n| x<br>‸ |");
  await test("enter in code", "```\nx|\n```", async () => { await key("Enter"); await type("y"); }, "```\nx\ny|\n```");

  console.log("lists");
  await test("tab indents an item", "- a\n- b|", () => key("Tab"), "- a\n  - b|");
  await test("shift+tab outdents", "- a\n  - b|", () => key("Tab", { shift: true }), "- a\n- b|");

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
  await test("types in table source", "| a |\n|---|\n| 1‸ |", () => type("2"), "| a |\n|---|\n| 12‸ |");
  await test("types in callout", "::: note\nab|\n:::", () => type("c"), "::: note\nabc|\n:::");
  await test("a GitHub alert is a callout; Enter goes on with its >", "> [!TIP]\n> Use *this*.\n>\n> Two.\n\nEnd|", async () => {
    // Away from the caret, its markers are hidden and its name shown.
    const shown = await evaluate("(b => b && [b.innerText.trim(), getComputedStyle(b.querySelector('.chead'), '::before').content].join('|'))(document.querySelector('.editor .b.callout.tip'))");
    if (shown !== 'Use this.\n\nTwo.|"Tip"') throw new Error(`shown as ${JSON.stringify(shown)}`);
    await key("ArrowUp");
    await key("ArrowUp");
    await key("End");
    await key("Enter");
    await type("x");
  }, "> [!TIP]\n> Use *this*.\n>\n> Two.\n> x|\n\nEnd");
  await test("<details> is a box headed by its summary", "<details>\n<summary>How to *install*</summary>\n\nRun it.\n</details>\n\nEnd|", async () => {
    const shown = await evaluate("(b => b && b.innerText.trim())(document.querySelector('.editor .b.callout.details'))");
    if (shown !== "How to install\n\nRun it.") throw new Error(`shown as ${JSON.stringify(shown)}`);
  }, "<details>\n<summary>How to *install*</summary>\n\nRun it.\n</details>\n\nEnd|");
  await test("<p align> centers what it holds, its tags hidden", "<p align=\"center\">\n  <b>Hi</b>\n</p>\n\nEnd|", async () => {
    const shown = await evaluate("(b => b && [b.innerText.trim(), getComputedStyle(b).textAlign].join('|'))(document.querySelector('.editor .b.aligned'))");
    if (shown !== "Hi|center") throw new Error(`shown as ${JSON.stringify(shown)}`);
  }, "<p align=\"center\">\n  <b>Hi</b>\n</p>\n\nEnd|");
  await test("<ol> items are numbered, their tags hidden", "<ol start=\"2\">\n  <li>One</li>\n  <li>Two</li>\n</ol>\n\nEnd|", async () => {
    const shown = await evaluate(`(b => b && JSON.stringify([b.innerText.trim(), getComputedStyle(b.querySelector('.lm.tag'), '::before').content, b.querySelector('.lm.tag').getBoundingClientRect().width < 30]))(document.querySelector('.editor .b.list'))`);
    // The <li> is there at no size (as a task box's source is); the rest hidden.
    if (shown !== JSON.stringify(["<li>One\n<li>Two", '"2."', true])) throw new Error(`shown as ${shown}`);
  }, "<ol start=\"2\">\n  <li>One</li>\n  <li>Two</li>\n</ol>\n\nEnd|");
  await test("a list in an <li> is drawn inside it", "<ul>\n  <li>Install\n    <ol>\n      <li>Download</li>\n      <li>Run</li>\n    </ol>\n  </li>\n  <li>Use</li>\n</ul>\n\nEnd|", async () => {
    const marks = await evaluate(`JSON.stringify([...document.querySelectorAll('.editor .lm.tag')].map(m => getComputedStyle(m, '::before').content))`);
    if (marks !== JSON.stringify(['"•"', '"1."', '"2."', '"•"'])) throw new Error(`marks ${marks}`);
    // Inner items indented alike, the outer at the margin, the source's spaces hidden.
    const lefts = await evaluate(`JSON.stringify([...document.querySelectorAll('.editor .lm.tag')].map(m => Math.round(m.getBoundingClientRect().left)))`);
    const [a, b, c, d] = JSON.parse(lefts);
    if (!(a === d && b === c && b > a + 10)) throw new Error(`marks at ${lefts}`);
    // No blank line where the inner list's tags were.
    const text = await evaluate("document.querySelector('.editor .b.list').innerText");
    if (/\n\s*\n/.test(text.trim())) throw new Error(`blank line in ${JSON.stringify(text)}`);
  }, "<ul>\n  <li>Install\n    <ol>\n      <li>Download</li>\n      <li>Run</li>\n    </ol>\n  </li>\n  <li>Use</li>\n</ul>\n\nEnd|");
  await test("an entity shows as its character away from the caret", "Tom &amp; Jerry &copy; 2024|", async () => {
    const shown = await evaluate(`JSON.stringify([...document.querySelectorAll('.editor .i.ent')].map(e => [getComputedStyle(e, '::after').content, getComputedStyle(e.querySelector('.mk')).display]))`);
    if (shown !== JSON.stringify([['"&"', "none"], ['"©"', "none"]])) throw new Error(`shown as ${shown}`);
  }, "Tom &amp; Jerry &copy; 2024|");
  await test("<code> shows its entities as characters away from the caret", "Use <code>&lt;div&gt;</code> here|", async () => {
    const shown = await evaluate(`(e => e && getComputedStyle(e, '::after').content)(document.querySelector('.editor code .i.ent'))`);
    if (shown !== '"<div>"') throw new Error(`shown as ${shown}`);
  }, "Use <code>&lt;div&gt;</code> here|");
  await test("<a name> anchors are hidden away from the caret", "<a name=\"top\"></a>\n\n# Title\n\nEnd|", async () => {
    const shown = await evaluate("(a => a && a.getBoundingClientRect().width)(document.querySelector('.editor .i.anchor'))");
    if (shown !== 0) throw new Error(`anchor drawn ${JSON.stringify(shown)} wide`);
  }, "<a name=\"top\"></a>\n\n# Title\n\nEnd|");
  await test("tab walks table cells and adds a row", "| a‸ | b |\n|---|---|\n| 1 | 2 |", async () => {
    await key("Tab");
    await type("B");
    await key("Tab");
    await key("Tab");
    await key("Tab");
    await type("3");
  }, "| a | B |\n|---|---|\n| 1 | 2 |\n| 3‸ |  |");
  await test("formats the table at the caret", "|a|bb|\n|-|-:|\n|1‸|2|", async () => {
    await key("t", { cmd: true, alt: true });
  }, "| a   |  bb |\n| --- | --: |\n| 1‸   |   2 |");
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
  // Marks what rinee puts on the clipboard, so pasting it back keeps the Markdown.
  const RINEE = '<meta name="generator" content="rinee">';
  await test("pasted formatting becomes Markdown", "Notes\n\n‸", async () => {
    await pasteHtml(
      '<meta charset="utf-8"><h2>Plan</h2><p>Ship <b>today</b>, see <a href="https://x.org/p">the plan</a>.</p><ul><li>one</li><li>two</li></ul>',
      "Plan\nShip today, see the plan.\none\ntwo");
  }, "Notes\n\n## Plan\n\nShip **today**, see [the plan](https://x.org/p).\n\n- one\n- two‸");
  await test("pasted Wikipedia math becomes a Typst formula", "‸", async () => {
    await pasteHtml(
      '<p>Energy <span class="mwe-math-element"><span style="display: none;"><math alttext="{\\displaystyle E=mc^{2}}"><semantics><mrow><mi>E</mi></mrow><annotation encoding="application/x-tex">{\\displaystyle E=mc^{2}}</annotation></semantics></math></span><img class="mwe-math-fallback-image-inline" src="https://wikimedia.org/x.svg" alt="{\\displaystyle E=mc^{2}}"></span> holds.</p>',
      "Energy E = m c 2 {\\displaystyle E=mc^{2}} holds.");
  }, "Energy $E=m c^2$ holds.‸");
  await test("an AI chat's LaTeX pastes as Typst math", "‸", async () => {
    await pasteHtml("", "Area \\(\\pi r^2\\), and\n\n\\[\n\\frac{a}{b}\n\\]");
  }, "Area $pi r^2$, and\n\n$$\nfrac(a, b)\n$$‸");
  await test("rinee's own copies paste their Markdown", "‸", async () => {
    await pasteHtml(RINEE + "<p><strong>x</strong> $y$</p>", "**x** $y$");
  }, "**x** $y$‸");
  await test("formatting pastes as text in a code block", "```\n‸\n```", async () => {
    await pasteHtml("<p><b>a</b> *b*</p>", "a *b*");
  }, "```\na *b*‸\n```");
  await test("a code editor's colours paste as plain text", "‸", async () => {
    await pasteHtml('<div style="white-space: pre;"><span style="color: #569cd6;">let</span> x = *p;</div>', "let x = *p;");
  }, "let x = *p;‸");
  const cmdClick = (sel) => evaluate(`document.querySelector(${JSON.stringify(sel)}).dispatchEvent(new MouseEvent("click", { metaKey: true, ctrlKey: true, bubbles: true, cancelable: true }))`);
  await test("cmd-clicking a #link goes to its heading", "See [the plan](#next-steps).\n\n# Intro\n\n## Next steps\n\nDo it.‸", async () => {
    await cmdClick('[data-href="#next-steps"]');
  }, "See [the plan](#next-steps).\n\n# Intro\n\n## ‸Next steps\n\nDo it.");
  await test("a #link to no heading goes nowhere", "See [x](#nowhere).\n\nEnd‸", async () => {
    await cmdClick('[data-href="#nowhere"]');
  }, "See [x](#nowhere).\n\nEnd‸");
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
  await test("the system's Font menu underlines and sets superscripts", "a |b| c", async () => {
    const format = (inputType) => evaluate(`document.querySelector(".editor").dispatchEvent(new InputEvent("beforeinput", { inputType: "${inputType}", bubbles: true, cancelable: true }))`);
    await format("formatUnderline");
    await format("formatSuperscript");
  }, "a <u>^|b|^</u> c");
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
  await test("types across highlighted code", "```js\nlet a| = \"s\";\n```", async () => {
    await type("b");
    for (let i = 0; i < 3; i++) await key("ArrowRight");
    await type("t");
    for (let i = 0; i < 2; i++) await key("ArrowRight");
    await type("!");
    if ((await evaluate("document.querySelectorAll('.tk-kw, .tk-str').length")) !== 2) throw new Error("not highlighted");
  }, "```js\nlet ab = t\"s!|\";\n```");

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
    await expectEq("document.querySelector('.link.missing')?.title", "No heading named #plan");
    await key("Backspace");
    await expectEq("document.querySelectorAll('.link.missing').length", 0);
  }, "See [the plan](#plan).\n\n# Plan‸");
  await test("a reference reads as its target away from the caret", "# A {#sec-a}\n\nSee @sec-a and @nope.|", async () => {
    await expectEq("getComputedStyle(document.querySelector('.ref[data-ref]'), '::before').content", '"Section 1"');
    await expectEq("document.querySelector('.ref[data-ref] .mk').getClientRects().length", 0);
    await expectEq("document.querySelector('.ref.missing').textContent", "@nope");
  }, "# A {#sec-a}\n\nSee @sec-a and @nope.|");
  {
    const doc = "---\nbibliography: refs.bib\n---\nAs @knuth:84 shows.|";
    await test("with a bibliography an unknown key is a citation", doc, async () => {
      await expectEq("document.querySelectorAll('.ref.missing').length", 0);
      await expectEq("document.querySelector('.ref').textContent", "@knuth:84");
    }, doc);
  }
  await test("a reference shows its label at the caret", "# A {#sec-a}\n\nSee @sec-a|.", async () => {
    await expectEq("getComputedStyle(document.querySelector('.ref[data-ref]'), '::before').content", "none");
    await expectEq("document.querySelector('.ref[data-ref] .mk').getClientRects().length", 1);
  }, "# A {#sec-a}\n\nSee @sec-a|.");

  await test("blocks are numbered like the PDF", "# A\n\n## B\n\n| a |\n|---|\n| 1 |\n: Speed\n\n$$ x $$ {#e}\n\nend‸", async () => {
    const before = (sel) => `getComputedStyle(document.querySelector(${JSON.stringify(sel)}), '::before').content`;
    await expectEq(before(".h2"), '"1.1"');
    await expectEq(before(".caption"), '"Table 1: "');
    await expectEq("getComputedStyle(document.querySelector('.mathblock'), '::after').content", '"(1)"');
  }, "# A\n\n## B\n\n| a |\n|---|\n| 1 |\n: Speed\n\n$$ x $$ {#e}\n\nend‸");

  const refDoc = "# Intro {#sec-intro}\n\n| a |\n|---|\n| 1 |\n: Speed {#tbl-speed}\n\n$$ x $$ {#eq-t}\n\nSee ";
  await test("typing @ suggests labels, Enter takes one", refDoc + "‸", async () => {
    await type("@t");
    await sleep(80);
    // Just below the caret, even though the table above was re-laid out.
    const gap = await evaluate("document.querySelector('.completion').getBoundingClientRect().top - getSelection().getRangeAt(0).getBoundingClientRect().bottom");
    if (Math.abs(gap - 4) > 1) throw new Error(`popup is ${gap}px below the caret`);
    await expectEq(
      "[...document.querySelectorAll('.completion li')].map(li => [...li.children].map(c => c.textContent).join(' ')).join(' / ')",
      "tbl-speed Table 1 / eq-t Equation 1 / sec-intro Section 1",
    );
    await key("Enter");
    await sleep(30);
    await expectEq("document.querySelectorAll('.completion').length", 0);
  }, refDoc + "@tbl-speed‸");
  await test("arrows pick a suggestion, Escape closes", refDoc + "‸", async () => {
    await type("@");
    await key("ArrowDown");
    await sleep(50);
    // The editor points a screen reader at the picked suggestion, and stops
    // once the list closes.
    const pointed = "(e => [e.getAttribute('aria-controls'), document.getElementById(e.getAttribute('aria-activedescendant'))?.firstElementChild?.textContent].join(','))(document.querySelector('.editor'))";
    await expectEq(pointed, "completion-list,sec-intro");
    await key("Escape");
    await expectEq("document.querySelectorAll('.completion').length", 0);
    await expectEq(pointed, ",");
    await type("e");
    await key("Tab");
  }, refDoc + "@eq-t‸");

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

  await test("a code fence suggests languages; a known one lets Enter start the code", "Code:\n\n‸", async () => {
    await type("```merm");
    await sleep(30);
    await expectEq("document.querySelector('.completion li')?.textContent", "mermaidMermaid diagram");
    await key("Enter");
    await key("Enter");
    await type("```py");
    await sleep(30);
    await expectEq("document.querySelectorAll('.completion').length", 0);
  }, "Code:\n\n```mermaid\n```py‸");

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

  await test("a :shortcode: shows its emoji away from the caret", "Go :tada:\n\nnext|", async () => {
    await expectEq("getComputedStyle(document.querySelector('.i.emoji'), '::after').content", '"🎉"');
    await expectEq("getComputedStyle(document.querySelector('.i.emoji > .mk')).display", "none");
    await load("Go :tada:\n\nnext", 9);
    await expectEq("document.querySelector('.i.emoji').classList.contains('on')", true);
    await type("!");
  }, "Go :tada:!|\n\nnext");

  await test("a comment shows dimmed and edits as text", "A\n\n<!-- note -->\n\nB|", async () => {
    await expectEq("(c => c.innerText + ':' + (getComputedStyle(c).color !== getComputedStyle(document.querySelector('.editor .b.p')).color))(document.querySelector('.editor .b.comment'))", "<!-- note -->:true");
    await load("A <!-- *x* --> B\n\nnext");
    await expectEq("(c => c.innerText + ':' + !document.querySelector('.editor em'))(document.querySelector('.editor .i.comment'))", "<!-- *x* --> :true");
    await load("A\n\n<!-- note -->\n\nB", 8);
    await type("s");
  }, "A\n\n<!-- s|note -->\n\nB");

  await test("HTML tags style their text, shown by the caret", "a <b>bold</b> and H<sub>2</sub>O\n\nnext|", async () => {
    await expectEq("[...document.querySelectorAll('.editor strong, .editor sub')].map(e => e.tagName + ':' + e.innerText).join(' ')", "STRONG:bold SUB:2");
    await load("Press <kbd>S</kbd>\n\nnext");
    await expectEq("(k => k.innerText + ':' + (getComputedStyle(k).borderBottomWidth === '2px'))(document.querySelector('.editor kbd'))", "S:true");
    await load("<u>under</u>\n\nnext");
    await expectEq("getComputedStyle(document.querySelector('.editor u')).textDecorationLine + ':' + document.querySelector('.editor u').innerText", "underline:under");
    await load("a <b>bold</b> and H<sub>2</sub>O\n\nnext", 6);
    await expectEq("document.querySelector('.editor strong').innerText", "<b>bold</b>");
    await type("!");
  }, "a <b>b!|old</b> and H<sub>2</sub>O\n\nnext");

  console.log("outline");
  await test("the outline lists sections and jumps to them", "# A\n\ntext\n\n## B\n\nmore|", async () => {
    await key("o", { cmd: true, shift: true });
    await sleep(50);
    await expectEq("[...document.querySelectorAll('.outline-item')].map(b => b.textContent).join(' / ')", "1A / 1.1B");
    await expectEq("document.querySelector('.outline-item.current[aria-current=location]')?.textContent", "1.1B");
    await evaluate("document.querySelector('.outline-item').click()");
    await sleep(30);
    await expectEq("document.querySelector('.outline-item.current[aria-current=location]')?.textContent", "1A");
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
    await expectEq(current, "60H59:true");
    await key("ArrowUp", { cmd: true, commands: ["MoveToBeginningOfDocument"] });
    await sleep(100);
    await expectEq(current, "1H0:true");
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
    await expectEq(at, "1.1B:solid");
    await key("End");
    await expectEq(at, "2C:solid");
    await key("ArrowUp");
    await key("Home");
    await expectEq(at, "1A:solid");
    await key("Enter");
    await sleep(30);
    await expectEq("document.querySelector('.outline-item.current')?.textContent", "1A");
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

  await test("a note written in place reads as its number, numbered with the others", "Fast^[In *tests*.] and[^n].\n\n[^n]: B.\n\n|", async () => {
    const refs = "[...document.querySelectorAll('.i.fnref')].map(r => getComputedStyle(r, '::before').content + ':' + r.title).join()";
    await expectEq(refs, '"1":In tests.,"2":B.');
    // One more, further on, comes third.
    await type("Up^[Top.]");
    await key("Home");
    await sleep(30);
    await expectEq(refs, '"1":In tests.,"2":B.,"3":Top.');
  }, "Fast^[In *tests*.] and[^n].\n\n[^n]: B.\n\n|Up^[Top.]");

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

  await test("a reference link goes where its definition says, once it has one", "See [the docs][d].\n\n|", async () => {
    const href = "document.querySelector('.link')?.dataset.href ?? 'text'";
    await expectEq(href, "text");
    await type("[D]: https://d.example");
    await sleep(30);
    await expectEq(href, "https://d.example");
    await expectEq("document.querySelector('.b.linkdef')?.textContent", "[D]: https://d.example");
  }, "See [the docs][d].\n\n[D]: https://d.example|");

  await test("<br> breaks the line, its tag shown only at the caret", "|One<br>two", async () => {
    const look = "(() => { const t = document.querySelector('.i.hb.tag'); return [t.classList.contains('on'), getComputedStyle(t, '::after').content !== 'none', getComputedStyle(t.querySelector('.mk')).display].join(); })()";
    await expectEq(look, "false,true,none");
    for (let i = 0; i < 3; i++) await key("ArrowRight");
    await sleep(30);
    await expectEq(look, "true,false,inline");
  }, "One|<br>two");

  await test("a footnote with no note is marked, until it has one", "See[^n].\n\n|", async () => {
    const title = "document.querySelector('.i.fnref')?.title";
    await expectEq(title, "No such footnote");
    await type("[^n]: Here.");
    await sleep(30);
    await expectEq(title, "Here.");
  }, "See[^n].\n\n[^n]: Here.|");

  await test("counts one word as one", "|a", async () => {
    await sleep(30);
    await expectEq("document.querySelector('.status-count').textContent", "1 word · 1 character");
  }, "|a");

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
    await type("@fig-$1");
    await key("Enter");
    await key("Enter", { cmd: true });
    await expectEq("wasmBindings.rinee_text()", "See @fig-3 and @fig-12.");
    await evaluate(regex);
    await key("Escape");
  }, "See @fig-3 and @fig-12|.");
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
    window.__TAURI__ = {
      core: { invoke: async (cmd, args) => {
        __calls.push(cmd);
        __args[cmd] = args;
        if (cmd === "save_image") return "assets/" + args.name;
        if (cmd === "import_image") return args.path.split("/").pop();
        if (cmd === "take_recovery") return preset("recovery", null);
        if (cmd === "custom_css") return preset("css", "");
        if (cmd === "show_document") return preset("shown", false);
        if (cmd === "read_file") return { path: args.path, text: preset("disk", ""), modified: preset("modified", 1) };
        if (cmd === "file_modified") return preset("modified", 1);
        if (cmd === "write_file") {
          if (args.expectedModified != null && preset("conflict", false)) throw "rinee:changed-on-disk";
          if (preset("writeError", false)) throw "disk full";
          return 2;
        }
        if (cmd === "export_pdf") return [];
        if (cmd === "export_png") { await new Promise(r => setTimeout(r, 150)); return []; }
        if (cmd === "print_pdf") return preset("printWarnings", []);
        if (cmd === "clipboard_text") return "<b>bold</b> *as typed*";
        if (cmd === "documents_under") return window.__under ?? [];
        if (cmd === "images_under") return window.__images ?? [];
        if (cmd === "search_folder") return window.__hits ?? [];
        if (cmd === "create_document") return args.dir + "/Untitled.rin";
        if (cmd === "rename_document" || cmd === "rename_file") {
          if (args.name.includes("/")) throw "“" + args.name + "” cannot be a file name.";
          return args.path.replace(/[^/]*$/, args.name.includes(".") ? args.name : args.name + ".md");
        }
        if (cmd === "list_folder") return window.__folders?.[args.dir] ?? { folders: [], documents: window.__docs ?? [] };
        if (cmd === "drop_info") return window.__dropInfo ?? { text: null, copy: false };
        if (cmd === "format_citations") {
          if (args.bibliography === "gone.bib") throw "gone.bib: not found";
          const keys = args.keys.filter(k => k !== "nobody");
          return { cites: Object.fromEntries(keys.map((k, i) => [k, "[" + (i + 1) + "]"])), entries: keys.map((k, i) => "[" + (i + 1) + "] " + k), missing: args.keys.includes("nobody") ? ["nobody"] : [], available: [["knuth:84", "Knuth 1984 · The TeXbook"]] };
        }
        if (cmd === "render_math" && args.math.includes("\\\\")) throw "unknown variable: lpha. LaTeX hint";
        if (cmd === "render_math" && args.math.trim() === "drawn") return '<svg class="drawn"></svg>';
        if (cmd === "render_diagram") {
          if (args.code.includes("A --> B")) return '<svg class="drawn"><text>A</text><text>B</text></svg>';
          throw "unexpected token";
        }
        if (cmd === "image_src" && args.url === "shown.png") return "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
        if (cmd === "render_math" || cmd === "image_src") throw "unavailable";
        return null;
      } },
      webviewWindow: { getCurrentWebviewWindow: () => ({ listen: async (name, cb) => { (__listeners[name] ??= []).push(cb); return () => {}; } }) },
      dialog: { save: async (options) => { __calls.push("dialog_save"); __args.dialog_save = options; return preset("savePath", "/docs/report.md"); }, open: async () => { __calls.push("dialog_open"); return window.__openPath ?? null; }, message: async () => { document.activeElement?.blur(); return preset("answer", "Ok"); } },
      opener: { openUrl: async () => {} },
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

  console.log("images (in the app)");
  await test("a pasted image is saved, then linked after the paragraph", "one tw|o\n\nthree", async () => {
    await pasteImage("shot 1.png");
    await sleep(100);
    await expectEq(calls("write_file", "save_image"), "write_file,save_image");
  }, "one two\n\n![](<assets/shot 1.png>)|\n\nthree");
  await test("a dropped image is linked where it lands", "first\n\nsecond", async () => {
    await evaluate(`(() => {
      const r = document.querySelector(".editor .b").getBoundingClientRect();
      __listeners["tauri://drag-drop"][0]({ payload: {
        paths: ["/pics/chart.png"],
        position: { x: (r.left + 5) * devicePixelRatio, y: (r.top + 5) * devicePixelRatio },
      } });
    })()`);
    await sleep(100);
  }, "first\n\n![](chart.png)|\n\nsecond");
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
  }, "first\n\n![](plot.png)|\n\nsecond");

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

  console.log("recovery");
  await test("unsaved work is copied for recovery after a pause", "draft|", async () => {
    await type("s");
    await sleep(2300);
    await expectEq("JSON.stringify(__args.save_recovery)", JSON.stringify({ text: "drafts" }));
  }, "drafts|");
  {
    await reloadApp({ recovery: { path: "/docs/a.md", text: "saved plus more" }, disk: "saved" });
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
    await openFile("/docs/a.md");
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
    await openFile("/docs/a.md");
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
    await openFile("/docs/b.md");
    const text = await evaluate("wasmBindings.rinee_text()");
    const args = await evaluate("JSON.stringify(__args.open_in_new_window ?? null)");
    const ok = text === "mine" && args === JSON.stringify({ path: "/docs/b.md" }) && !(await evaluate("__calls.includes('read_file')"));
    results.push(ok);
    console.log(ok ? "  ok  a file opened from outside gets its own window when this one is in use" : `FAIL  a file opened from outside gets its own window (${JSON.stringify(text)}, ${args})`);
  }
  {
    // File › Open follows the same rule, without asking about this window's work.
    await reloadApp({ disk: "other" });
    await type("mine");
    await evaluate(`window.__openPath = "/docs/c.md"; __listeners["menu"][0]({ payload: "open" })`);
    await sleep(150);
    await evaluate("window.__openPath = null");
    const text = await evaluate("wasmBindings.rinee_text()");
    const args = await evaluate("JSON.stringify(__args.open_in_new_window ?? null)");
    const ok = text === "mine" && args === JSON.stringify({ path: "/docs/c.md" }) && !(await evaluate("__calls.includes('message')"));
    results.push(ok);
    console.log(ok ? "  ok  File › Open puts a file in a new window when this one is in use" : `FAIL  File › Open puts a file in a new window (${JSON.stringify(text)}, ${args})`);
  }
  {
    // Dropped documents: the first fills this blank window, the next gets its own.
    await reloadApp({ disk: "dropped" });
    await evaluate(`__listeners["tauri://drag-drop"][0]({ payload: { paths: ["/docs/d.md", "/docs/e.md"], position: { x: 10, y: 10 } } })`);
    await sleep(200);
    const text = await evaluate("wasmBindings.rinee_text()");
    const read = await evaluate("JSON.stringify(__args.read_file)");
    const other = await evaluate("JSON.stringify(__args.open_in_new_window ?? null)");
    const ok = text === "dropped" && read === JSON.stringify({ path: "/docs/d.md" }) && other === JSON.stringify({ path: "/docs/e.md" });
    results.push(ok);
    console.log(ok ? "  ok  dropped documents open like any other" : `FAIL  dropped documents open like any other (${JSON.stringify(text)}, ${read}, ${other})`);
  }
  for (const [answer, want, clean] of [["Revert", "saved", true], ["Cancel", "saved!", false]]) {
    // Revert to Saved: asks, then reloads the file (or keeps the changes).
    await reloadApp({ disk: "saved", answer });
    await openFile("/docs/r.md");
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
  for (const [savePath, note] of [["/docs/f.typ", ""], ["/elsewhere/f.typ", ": keep it beside the document to find its images"]]) {
    // Export Typst writes the source, noting when it lands away from the images.
    await reloadApp({ disk: "# Plan", savePath });
    await openFile("/docs/f.md");
    await evaluate(`__listeners["menu"][0]({ payload: "export_typst" })`);
    await sleep(100);
    const args = await evaluate("JSON.stringify(__args.export_typst)");
    const msg = await evaluate("document.querySelector('.status-msg').textContent");
    const ok = args === JSON.stringify({ markdown: "# Plan", outPath: savePath }) && msg === `Exported f.typ${note}`;
    results.push(ok);
    console.log(ok ? `  ok  Export Typst to ${savePath}` : `FAIL  Export Typst to ${savePath} (${args}, ${msg})`);
  }
  {
    // Save As keeps an open file's name and extension: a .md stays .md.
    await reloadApp({ disk: "# Plan", savePath: null });
    await openFile("/docs/a.md");
    await evaluate(`__listeners["menu"][0]({ payload: "save_as" })`);
    await sleep(100);
    const name = await evaluate("__args.dialog_save?.defaultPath");
    results.push(name === "/docs/a.md");
    console.log(name === "/docs/a.md" ? "  ok  Save As keeps a .md file's name" : `FAIL  Save As keeps a .md file's name (${name})`);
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
    // Print sends the document, and says when the PDF has warnings.
    await reloadApp({ disk: "# Plan", printWarnings: ["image x.png was not found"] });
    await openFile("/docs/p.md");
    await evaluate(`__listeners["menu"][0]({ payload: "print" })`);
    await sleep(100);
    const args = await evaluate("JSON.stringify(__args.print_pdf)");
    const msg = await evaluate("document.querySelector('.status-msg').textContent");
    const ok = args === JSON.stringify({ markdown: "# Plan", docPath: "/docs/p.md", title: "p.md" })
      && msg === "Printing with 1 warning(s): image x.png was not found";
    results.push(ok);
    console.log(ok ? "  ok  Print sends the document as a PDF" : `FAIL  Print sends the document (${args}, ${msg})`);
  }
  {
    // Show in Finder: an untitled document says to save first; a saved one asks the backend.
    await reloadApp({ disk: "saved" });
    await evaluate(`__listeners["menu"][0]({ payload: "show_in_folder" })`);
    await sleep(50);
    const msg = await evaluate("document.querySelector('.status-msg').textContent");
    const askedBefore = await evaluate("__calls.includes('show_in_folder')");
    await openFile("/docs/f.md");
    await evaluate(`__listeners["menu"][0]({ payload: "show_in_folder" })`);
    await sleep(50);
    const args = await evaluate("JSON.stringify(__args.show_in_folder)");
    const ok = msg === "This document has no file yet: save it first" && !askedBefore && args === JSON.stringify({ path: "/docs/f.md" });
    results.push(ok);
    console.log(ok ? "  ok  Show in Finder shows the document's file" : `FAIL  Show in Finder (${msg}, ${askedBefore}, ${args})`);
  }
  {
    // A file another window already shows is brought forward, not reopened.
    await reloadApp({ disk: "other", shown: true });
    await openFile("/docs/b.md");
    const calls = await evaluate("JSON.stringify(__calls.filter(c => ['read_file', 'open_in_new_window'].includes(c)))");
    const asked = await evaluate("JSON.stringify(__args.show_document)");
    const ok = calls === "[]" && asked === JSON.stringify({ path: "/docs/b.md" });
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
    const want = "Intro\n\n| Tool | Column |\n| ------ | ------ |\n| Cell   | Cell   |";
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
    const ok = title === "unknown variable: lpha. LaTeX hint";
    results.push(ok);
    console.log(ok ? "  ok  a formula that fails to render says why" : `FAIL  math error (${title})`);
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

  await test("Increase and Decrease Heading Level step a line along the heading ladder", "Plan|", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "heading_up" })`);
    await evaluate(`__listeners["menu"][0]({ payload: "heading_up" })`);
    await evaluate(`__listeners["menu"][0]({ payload: "heading_down" })`);
    await evaluate(`__listeners["menu"][0]({ payload: "heading_up" })`);
  }, "##### Plan|");
  for (const [name, start, id, end] of [
    ["Heading 2 on an underlined heading writes it with #s", "Tit|le\n=====\n\nnext", "heading_2", "## Tit|le\n\nnext"],
    ["Increase Heading Level on an underlined heading", "Tit|le\n---\n\nnext", "heading_up", "# Tit|le\n\nnext"],
  ]) {
    await test(name, start, async () => {
      await evaluate(`__listeners["menu"][0]({ payload: "${id}" })`);
      await sleep(30);
    }, end);
  }

  {
    const src = "# Plan\n\nShip **today**.";
    await load(src, src.length);
    await evaluate(`document.addEventListener("copy", e => {
      window.__copied = { html: e.clipboardData.getData("text/html"), text: e.clipboardData.getData("text/plain") };
    }, { once: true })`);
    // Copying needs a user gesture, as a menu click is.
    await send("Runtime.evaluate", { expression: `__listeners["menu"][0]({ payload: "copy_rich" })`, userGesture: true });
    const c = await evaluate("window.__copied");
    const ok = c?.text === src && c.html === RINEE + "<h1 id=\"plan\">1 Plan</h1>\n<p>Ship <strong>today</strong>.</p>\n";
    results.push(ok);
    console.log(ok ? "  ok  copy as rich text puts formatted HTML on the clipboard" : `FAIL  rich copy (${JSON.stringify(c)})`);
  }
  {
    const src = "# Plan\n\nShip **today**. ![logo](img/logo.png)";
    await load(src, src.length);
    await evaluate(`document.addEventListener("copy", e => {
      window.__copied = { html: e.clipboardData.getData("text/html"), text: e.clipboardData.getData("text/plain") };
    }, { once: true })`);
    await send("Runtime.evaluate", { expression: `__listeners["menu"][0]({ payload: "copy_html" })`, userGesture: true });
    const c = await evaluate("window.__copied");
    // Without a gesture (as in the app) the backend writes it as text.
    await evaluate(`document.addEventListener("copy", e => e.stopImmediatePropagation(), { capture: true, once: true })`);
    await evaluate(`__listeners["menu"][0]({ payload: "copy_html" })`);
    await sleep(50);
    const a = await evaluate("__args.write_clipboard_text");
    const ok = c?.html === "" && c.text.startsWith('<h1 id="plan">1 Plan</h1>') && c.text.includes('src="img/logo.png"')
      && !c.text.includes("rinee") && a?.text === c.text;
    results.push(ok);
    console.log(ok ? "  ok  copy as HTML code puts the HTML source on the clipboard as text" : `FAIL  html copy (${JSON.stringify(c)}, ${JSON.stringify(a)})`);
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
    // In the app the menu command reaches the page without a user gesture,
    // so WebKit fires no copy event; the backend writes the clipboard
    // instead. (Chrome copies anyway: the event is stopped here.)
    const src = "# Plan\n\nShip **today**.";
    await load(src, src.length);
    await evaluate(`document.addEventListener("copy", e => e.stopImmediatePropagation(), { capture: true, once: true })`);
    await evaluate(`__listeners["menu"][0]({ payload: "copy_rich" })`);
    await sleep(50);
    const a = await evaluate("__args.write_clipboard_html");
    const ok = a?.text === src && a.html === RINEE + "<h1 id=\"plan\">1 Plan</h1>\n<p>Ship <strong>today</strong>.</p>\n";
    results.push(ok);
    console.log(ok ? "  ok  rich copy without a user gesture goes through the backend" : `FAIL  rich copy fallback (${JSON.stringify(a)})`);
  }
  {
    const src = "# One\n\n# Two\n\nBody.";
    await load(src, src.indexOf("# Two"), src.length);
    await evaluate(`document.addEventListener("copy", e => {
      window.__copied = { html: e.clipboardData.getData("text/html"), text: e.clipboardData.getData("text/plain") };
    }, { once: true })`);
    await send("Runtime.evaluate", { expression: `__listeners["menu"][0]({ payload: "copy_rich" })`, userGesture: true });
    const c = await evaluate("window.__copied");
    const ok = c?.text === "# Two\n\nBody." && c.html.startsWith(RINEE + "<h1 id=\"two\">2 Two</h1>");
    results.push(ok);
    console.log(ok ? "  ok  a copied section keeps its number" : `FAIL  rich copy of a part (${JSON.stringify(c)})`);
  }
  {
    await reloadApp();
    await load("---\nbibliography: refs.bib\n---\nAs @knuth shows");
    await type(".");
    // Citations are formatted after a pause in typing, before any copy.
    await sleep(2400);
    await evaluate(`document.addEventListener("copy", e => {
      window.__copied = { html: e.clipboardData.getData("text/html") };
    }, { once: true })`);
    await send("Runtime.evaluate", { expression: `__listeners["menu"][0]({ payload: "copy_rich" })`, userGesture: true });
    const c = await evaluate("window.__copied");
    const ok = !!c?.html.includes('As <span class="cite">[1]</span> shows.') && c.html.includes("<li>[1] knuth</li>");
    results.push(ok);
    console.log(ok ? "  ok  a rich copy cites the bibliography" : `FAIL  rich copy citations (${JSON.stringify(c)})`);
  }
  {
    await reloadApp();
    await load("---\nbibliography: refs.bib\n---\nAs @knuth and @nobody show");
    await type(".");
    await sleep(2400);
    const marked = await evaluate(`[...document.querySelectorAll('.ref.missing')].map(e => e.textContent + ":" + e.title).join()`);
    await load("---\nbibliography: gone.bib\n---\nAs @knuth shows");
    await type(".");
    await sleep(2400);
    const gone = await evaluate(`[...document.querySelectorAll('.ref.missing')].map(e => e.textContent).join()`);
    const ok = marked === "@nobody:Not in the bibliography" && gone === "@knuth";
    results.push(ok);
    console.log(ok ? "  ok  citations the bibliography lacks are marked as you type" : `FAIL  uncited marks (${marked} / ${gone})`);
  }
  {
    await reloadApp();
    await load("---\nbibliography: refs.bib\n---\nAs @knuth shows");
    await type(".");
    await sleep(2400);
    const asks = () => evaluate("__calls.filter(c => c === 'format_citations').length");
    const first = await asks();
    // An unchanged document is not formatted again after another pause...
    await type(" ");
    await key("Backspace");
    await sleep(2400);
    const paused = await asks();
    // ...but coming back to the window reads the bibliography again.
    await evaluate("window.dispatchEvent(new Event('focus'))");
    await sleep(150);
    const focused = await asks();
    const ok = first === 1 && paused === 1 && focused === 2;
    results.push(ok);
    console.log(ok ? "  ok  returning to the window rereads the bibliography" : `FAIL  bibliography reread (${first}, ${paused}, ${focused})`);
  }
  await reloadApp();
  await test("typing @ suggests bibliography keys", "---\nbibliography: refs.bib\n---\nSee @knuth:84.\n\nAs ‸", async () => {
    // The keys arrive after a pause in typing.
    await type(".");
    await sleep(2400);
    await key("Backspace");
    await type("@kn");
    await sleep(80);
    await expectEq(
      "[...document.querySelectorAll('.completion li')].map(li => [...li.children].map(c => c.textContent).join(' ')).join(' / ')",
      "knuth:84 Knuth 1984 · The TeXbook",
    );
    await key("Enter");
  }, "---\nbibliography: refs.bib\n---\nSee @knuth:84.\n\nAs @knuth:84‸");

  {
    await reloadApp({ disk: "See [the ideas]" });
    await openFile("/docs/notes/plan.md");
    await evaluate(`window.__under = ["/docs/notes/plan.md", "/docs/notes/ideas.md", "/docs/notes/old/team notes.md"]`);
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
    const ok = all === "ideas.md / old/team%20notes.md" && some === "old/team%20notes.md"
      && s.text === "See [the ideas](old/team%20notes.md)";
    results.push(ok);
    console.log(ok ? "  ok  a link's path suggests the documents nearby" : `FAIL  link paths (${all} | ${some} | ${JSON.stringify(s)})`);
  }
  {
    await reloadApp({ disk: "A chart: ![chart]" });
    await openFile("/docs/notes/plan.md");
    await evaluate(`window.__under = ["/docs/notes/ideas.md"]; window.__images = ["/docs/notes/assets/chart.png", "/docs/notes/logo.svg"]`);
    await evaluate("document.querySelector('.editor').focus(); wasmBindings.rinee_select(17, 17)");
    await type("(ch");
    await sleep(80);
    const shown = await evaluate("[...document.querySelectorAll('.completion li .completion-label')].map(l => l.textContent).join(' / ')");
    await key("Enter");
    const s = await state();
    await evaluate("window.__under = null; window.__images = null");
    const ok = shown === "assets/chart.png" && s.text === "A chart: ![chart](assets/chart.png)";
    results.push(ok);
    console.log(ok ? "  ok  an image's path suggests the pictures nearby" : `FAIL  image paths (${shown} | ${JSON.stringify(s)})`);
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
    await reloadApp();
    await load('Logo <img src="shown.png" alt="Logo" title="Our logo" width=120> here.\n\nEnd', 0);
    await sleep(80);
    const shown = await evaluate("(() => { const i = document.querySelector('.editor .img img'); return i && [i.alt, i.style.width, i.title].join(); })()");
    const ok = shown === "Logo,120px,Our logo";
    results.push(ok);
    console.log(ok ? "  ok  an HTML <img> tag shows as its picture, at its width" : `FAIL  img tag (${shown})`);
  }

  {
    // A bare URL is a link, as on GitHub.
    const src = "Visit https://x.org/a, www.y.com or me@z.io.\n\nend";
    await load(src, src.length);
    await sleep(50);
    const shown = await evaluate("[...document.querySelectorAll('.editor .link')].map(l => l.dataset.href + '=' + l.innerText).join('|')");
    const ok = shown === "https://x.org/a=https://x.org/a|http://www.y.com=www.y.com|mailto:me@z.io=me@z.io";
    results.push(ok);
    console.log(ok ? "  ok  a bare URL is a link" : `FAIL  bare URL (${shown})`);
  }

  {
    // A link's title is its tooltip.
    const src = '[site](https://x.org "The site") and [ref][r]\n\n[r]: https://y.org (Ref)\n\nend';
    await load(src, src.length);
    await sleep(50);
    const shown = await evaluate("[...document.querySelectorAll('.editor .link')].map(l => l.title).join('|')");
    const ok = shown === "The site|Ref";
    results.push(ok);
    console.log(ok ? "  ok  a link's title is its tooltip" : `FAIL  link title (${shown})`);
  }

  {
    // Text indented 4 spaces after a blank line is a code block.
    const src = "Intro\n\n    let x = 1;\n    x\n\nend";
    await load(src, src.length);
    await sleep(50);
    const shown = await evaluate("[...document.querySelectorAll('.editor .b')].map(b => b.className.split(' ')[1]).join()");
    const ok = shown === "p,blank,code,blank,p";
    results.push(ok);
    console.log(ok ? "  ok  text indented four spaces is a code block" : `FAIL  indented code (${shown})`);
  }

  {
    // Code in a list item or a quote is drawn as a code block, without
    // the quote's `> ` on each line.
    const nested = "- ```\n  a\n  b\n  ```\n\n> ```\n> one\n> two\n> ```\n\nend";
    await load(nested, nested.length);
    await sleep(50);
    const [listBg, quoteBg, topBg, quoted, below] = await evaluate(`(() => {
      const bg = (el) => getComputedStyle(el).backgroundColor;
      const probe = document.createElement("div");
      probe.className = "b code";
      document.querySelector(".editor").append(probe);
      const top = bg(probe);
      probe.remove();
      const [list, quote] = document.querySelectorAll(".editor .nb.code");
      // Beside its bullet, not on a line of its own under it.
      const below = list.getBoundingClientRect().top - list.closest(".li").getBoundingClientRect().top;
      return [bg(list), bg(quote), top, quote.innerText, below];
    })()`);
    const ok = listBg === topBg && quoteBg === topBg && topBg !== "rgba(0, 0, 0, 0)" && quoted === "one\ntwo" && below < 5;
    results.push(ok);
    console.log(ok ? "  ok  code in a list or quote is a code block" : `FAIL  nested code (${listBg} ${quoteBg} ${topBg} ${JSON.stringify(quoted)} ${below})`);
  }

  {
    // A table's `\|` in code reads as `|` away from the caret.
    const piped = "| a | b |\n|---|---|\n| `x \\| y` | z |\n\nend";
    await load(piped, piped.length);
    await sleep(50);
    const shown = await evaluate("document.querySelector('.editor .table code').innerText");
    const ok = shown === "x | y";
    results.push(ok);
    console.log(ok ? "  ok  a table's escaped pipe in code reads as a pipe" : `FAIL  table pipe (${shown})`);
  }

  {
    // A setext heading: its underline hidden away from the caret, shown by it.
    const h1 = "(h => h.tagName + ':' + h.innerText.trim() + ':' + Math.round(h.getBoundingClientRect().height))(document.querySelector('.editor .h1'))";
    await load("# Title\n\nnext", 13);
    await sleep(50);
    const atx = await evaluate(h1);
    await load("Title\n=====\n\nnext", 17);
    await sleep(50);
    const away = await evaluate(h1);
    await load("Title\n=====\n\nnext", 2);
    await sleep(50);
    const by = await evaluate("document.querySelector('.editor .h1').innerText.replace(/\\s+/g, ' ').trim()");
    const ok = away === atx && atx.startsWith("DIV:Title:") && by === "Title =====";
    results.push(ok);
    console.log(ok ? "  ok  a setext heading hides its underline away from the caret" : `FAIL  setext (${atx} | ${away} | ${by})`);
  }

  {
    await load('A <span style="color:red">red *word*</span> and <font color="#0000ff">blue</font>.\n\nEnd', 0);
    await sleep(50);
    const shown = await evaluate("[...document.querySelectorAll('.editor .b.p span.color')].map(e => e.innerText + ':' + getComputedStyle(e).color).join('|')");
    const ok = shown === "red word:rgb(255, 0, 0)|blue:rgb(0, 0, 255)";
    results.push(ok);
    console.log(ok ? "  ok  <span style=color> and <font color> color their text" : `FAIL  color tags (${shown})`);
  }

  {
    // Increase Contrast and Reduce Motion, in both themes.
    const muted = "getComputedStyle(document.documentElement).getPropertyValue('--muted').trim()";
    const plain = await evaluate(muted);
    await send("Emulation.setEmulatedMedia", { features: [...LIGHT, { name: "prefers-contrast", value: "more" }, { name: "prefers-reduced-motion", value: "reduce" }] });
    const light = await evaluate(muted);
    await evaluate("document.documentElement.setAttribute('data-theme', 'dark')");
    const dark = await evaluate(muted);
    await evaluate("document.documentElement.removeAttribute('data-theme')");
    const fade = "(e => { e.classList.add('focus'); const t = getComputedStyle(e.querySelector('.b')).transitionDuration; e.classList.remove('focus'); return t; })(document.querySelector('.editor'))";
    const still = await evaluate(fade);
    await send("Emulation.setEmulatedMedia", { features: LIGHT });
    const fades = await evaluate(fade);
    const ok = plain === "#8b949e" && light === "#57606a" && dark === "#adb5bd" && still === "0s" && fades === "0.2s";
    results.push(ok);
    console.log(ok ? "  ok  Increase Contrast strengthens faint text; Reduce Motion stops the fade" : `FAIL  contrast/motion (${plain} ${light} ${dark} ${still} ${fades})`);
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
    const ok = seen === "dialog_save,export_pdf,export_pdf" && out === "/docs/report.md";
    results.push(ok);
    console.log(ok ? "  ok  exporting again reuses the last PDF's path" : `FAIL  export again (${seen}, ${out})`);
  }
  {
    await reloadApp();
    await load("---\ntitle: Q4 plan\n---\nShip **today**, $drawn$ and $raw$.\n\nEnd", 0);
    await sleep(150);
    await evaluate(`__listeners["menu"][0]({ payload: "export_html" })`);
    await sleep(100);
    const a = await evaluate("__args.write_file");
    const ok = !!a && a.path === "/docs/report.md" && a.text.startsWith("<!doctype html>")
      && a.text.includes("<title>Q4 plan</title>")
      && a.text.includes('<p>Ship <strong>today</strong>, <svg class="drawn"></svg> and <code class="math">raw</code>.</p>');
    results.push(ok);
    console.log(ok ? "  ok  export HTML saves a web page" : `FAIL  export HTML (${JSON.stringify(a)?.slice(0, 200)})`);
  }
  {
    await reloadApp();
    const code = "```mermaid\nflowchart LR\n  A --> B\n```\n\n```mermaid\nflowchart LR\n  A -->\n```\n\nnext";
    await load(code);
    await sleep(150);
    const drawn = await evaluate("(s => s && s.textContent)(document.querySelector('.editor .w.diagram svg'))");
    const failed = await evaluate("document.querySelector('.editor .math-error')?.title");
    await load(code, 5);
    await sleep(150);
    const source = await evaluate("document.querySelectorAll('.editor .w.diagram').length");
    await evaluate(`__listeners["menu"][0]({ payload: "export_html" })`);
    await sleep(100);
    const page = await evaluate("__args.write_file?.text ?? ''");
    const exported = page.includes('<div class="diagram"><svg class="drawn"><text>A</text><text>B</text></svg></div>')
      && page.includes('<code class="language-mermaid">') && page.includes('A --&gt;</code>');
    await load(code);
    await sleep(100);
    await evaluate("document.documentElement.setAttribute('data-theme', 'light')");
    const light = await evaluate("getComputedStyle(document.querySelector('.editor .w.diagram svg')).filter");
    await evaluate("document.documentElement.setAttribute('data-theme', 'dark')");
    const dark = await evaluate("getComputedStyle(document.querySelector('.editor .w.diagram svg')).filter");
    await evaluate("document.documentElement.removeAttribute('data-theme')");
    const themed = light === "none" && dark.startsWith("invert(0.88)");
    const ok = drawn === "AB" && failed === "unexpected token" && source === 0 && exported && themed;
    results.push(ok);
    console.log(ok ? "  ok  a mermaid block draws its diagram, its source by the caret" : `FAIL  diagram (${drawn}, ${failed}, ${source}, ${exported}, ${light}, ${dark})`);
  }
  {
    await reloadApp({ disk: "# Plan {#sec-plan}\n\nA ==key== point, see @sec-plan.\n\n![Chart](img/a.png)\n", savePath: "/docs/out/plan.md" });
    await openFile("/docs/plan.rin");
    await evaluate(`__listeners["menu"][0]({ payload: "export_markdown" })`);
    await sleep(100);
    const a = await evaluate("__args.write_file");
    const name = await evaluate("__args.dialog_save?.defaultPath");
    const ok = !!a && a.path === "/docs/out/plan.md" && name === "/docs/plan.md"
      && a.text === "# 1 Plan\n\nA <mark>key</mark> point, see [Section 1](#1-plan).\n\n![Chart](../img/a.png)\n\n*Figure 1: Chart*\n";
    results.push(ok);
    console.log(ok ? "  ok  export Markdown saves standard Markdown" : `FAIL  export Markdown (${name} ${JSON.stringify(a)?.slice(0, 300)})`);
  }
  {
    await reloadApp({ disk: "Notes", savePath: null });
    await openFile("/docs/plan.md");
    await evaluate(`__listeners["menu"][0]({ payload: "export_markdown" })`);
    await sleep(100);
    const name = await evaluate("__args.dialog_save?.defaultPath");
    const ok = name === "/docs/plan (exported).md";
    results.push(ok);
    console.log(ok ? "  ok  a Markdown document isn't offered its own file to export over" : `FAIL  export Markdown name (${name})`);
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
    await evaluate(`window.__docs = ["/docs/a.md", "/docs/b.rin"]`);
    await openFile("/docs/a.md");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(100);
    const items = await evaluate(`[...document.querySelectorAll(".files .outline-item")].map(b => b.textContent + (b.getAttribute("aria-current") === "page" ? "*" : ""))`);
    await evaluate(`document.querySelectorAll(".files .outline-item")[1].click()`);
    await sleep(150);
    const read = await evaluate("JSON.stringify(__args.read_file)");
    const now = await evaluate(`[...document.querySelectorAll(".files .outline-item")].map(b => b.getAttribute("aria-current") === "page")`);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); window.__docs = null`);
    const ok = JSON.stringify(items) === '["a.md*","b.rin"]' && read === JSON.stringify({ path: "/docs/b.rin" })
      && JSON.stringify(now) === "[false,true]";
    results.push(ok);
    console.log(ok ? "  ok  the Files panel lists the documents beside this one and opens them" : `FAIL  Files panel (${JSON.stringify(items)}, ${read}, ${JSON.stringify(now)})`);
  }
  {
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__folders = {
      "/docs": { folders: ["/docs/notes"], documents: ["/docs/a.md"] },
      "/docs/notes": { folders: [], documents: ["/docs/notes/c.md"] },
    }`);
    await openFile("/docs/a.md");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(100);
    const entries = `[...document.querySelectorAll(".files .outline-item")].map(b => b.textContent.trim() + "@" + b.style.paddingLeft).join(" ")`;
    const closed = await evaluate(entries);
    await evaluate(`document.querySelector(".files .folder").click()`);
    await sleep(100);
    const opened = await evaluate(entries);
    await evaluate(`[...document.querySelectorAll(".files .outline-item")].find(b => b.textContent.includes("c.md")).click()`);
    await sleep(150);
    const read = await evaluate("__args.read_file?.path");
    const after = await evaluate(entries);
    await evaluate(`document.querySelector(".files .folder").click()`);
    await sleep(100);
    const shut = await evaluate(entries);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); window.__folders = null`);
    const ok = closed === "▸ notes@10px a.md@10px" && opened === "▾ notes@10px c.md@24px a.md@10px"
      && read === "/docs/notes/c.md" && after === opened && shut === closed;
    results.push(ok);
    console.log(ok ? "  ok  the Files panel opens folders and their documents" : `FAIL  Files folders (${closed} | ${opened} | ${read} | ${after} | ${shut})`);
  }
  {
    // A right click on a document or folder there asks for its menu.
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__folders = { "/docs": { folders: ["/docs/notes"], documents: ["/docs/a.md"] } }`);
    await openFile("/docs/a.md");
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
    const ok = docPrevented && doc === '{"path":"/docs/a.md","document":true}' && folder === '{"path":"/docs/notes","document":false}';
    results.push(ok);
    console.log(ok ? "  ok  a right click in the Files panel asks for the file's menu" : `FAIL  Files menu (${docPrevented} ${doc} ${folder})`);
  }
  {
    // A long list: the document open is scrolled into sight, once.
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__docs = Array.from({ length: 60 }, (_, i) => "/docs/d" + i + ".md")`);
    await openFile("/docs/d50.md");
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
      "/docs": { folders: ["/docs/notes"], documents: ["/docs/a.md"] },
      "/docs/notes": { folders: [], documents: ["/docs/notes/c.md"] },
    }`);
    await openFile("/docs/a.md");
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
    const ok = JSON.stringify(seen) === JSON.stringify(["-1,0", 3, "c.md", "solid", "+ New Document", "a.md", "▾ notes", 2, "▸ notes"]) && text === "Text";
    results.push(ok);
    console.log(ok ? "  ok  the Files panel moves and opens folders from the keyboard" : `FAIL  Files keys (${JSON.stringify(seen)} ${JSON.stringify(text)})`);
  }
  {
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__folders = {
      "/docs": { folders: ["/docs/notes"], documents: ["/docs/a.md"] },
      "/docs/notes": { folders: [], documents: ["/docs/notes/c.md"] },
    }`);
    await openFile("/docs/a.md");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" })`);
    await sleep(100);
    await evaluate(`window.__under = ["/docs/notes/c.md"]; __listeners["menu"][0]({ payload: "quick_open" })`);
    await sleep(100);
    await key("Enter");
    await sleep(200);
    await evaluate("window.__under = null");
    const shown = await evaluate(`[...document.querySelectorAll(".files .outline-item")].map(b => b.textContent.trim() + (b.classList.contains("current") ? "*" : "")).join(" ")`);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_files" }); window.__folders = null`);
    const ok = shown === "▾ notes c.md* a.md";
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
    const src = "# Intro\n\n[TOC]\n\n## Scope\n\nText";
    await load(src);
    const items = () => evaluate(`[...document.querySelectorAll(".toc-item")].map(i => i.textContent).join(" | ")`);
    const listed = await items();
    // Renaming a heading elsewhere redraws the list.
    await load(src, src.indexOf("Scope") + 5);
    await type("s");
    const renamed = await items();
    const [cx, cy] = await evaluate("(() => { const r = document.querySelectorAll('.toc-item')[1].getBoundingClientRect(); return [r.left + 10, r.top + 6]; })()");
    for (const type of ["mousePressed", "mouseReleased"]) await send("Input.dispatchMouseEvent", { type, x: cx, y: cy, button: "left", clickCount: 1 });
    await sleep(50);
    const { sel } = await state();
    const ok = listed === "1 Intro | 1.1 Scope" && renamed === "1 Intro | 1.1 Scopes" && sel.join() === `${src.indexOf("Scope")},${src.indexOf("Scope")}`;
    results.push(ok);
    console.log(ok ? "  ok  [TOC] lists the headings live and goes to one clicked" : `FAIL  [TOC] (${listed} | ${renamed} | ${sel})`);
  }
  {
    await reloadApp({ disk: "Text" });
    await openFile("/docs/draft.md");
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
    const ok = picked === "draft" && asked === JSON.stringify({ path: "/docs/draft.md", name: "final.md" })
      && status === "final.md • edited" && closed && refused === "“a/b” cannot be a file name.";
    results.push(ok);
    console.log(ok ? "  ok  File › Rename… renames the document, unsaved changes kept" : `FAIL  Rename (${picked} | ${asked} | ${status} | ${closed} | ${refused})`);
  }
  {
    // Rename… from another document's right click in the Files panel
    // renames that one, this window's staying as it is.
    await reloadApp({ disk: "Text" });
    await openFile("/docs/draft.md");
    await evaluate(`__listeners["menu"][0]({ payload: "rename:/docs/notes.md" })`);
    await sleep(100);
    const picked = await evaluate(`(i => i.value.slice(i.selectionStart, i.selectionEnd))(document.querySelector(".rename-input"))`);
    await type("ideas");
    await key("Enter");
    await sleep(150);
    const asked = await evaluate("JSON.stringify(__args.rename_file)");
    const own = await evaluate("JSON.stringify(__args.rename_document ?? null)");
    const status = await evaluate(`document.querySelector(".status-file").textContent`);
    const closed = await evaluate(`!document.querySelector(".rename-input")`);
    const ok = picked === "notes" && asked === JSON.stringify({ path: "/docs/notes.md", name: "ideas.md" })
      && own === "null" && status === "draft.md" && closed;
    results.push(ok);
    console.log(ok ? "  ok  Rename… in the Files panel renames another document" : `FAIL  Rename other (${picked} | ${asked} | ${own} | ${status} | ${closed})`);
  }
  for (const answer of ["Cancel", "Don't Save"]) {
    await reloadApp({ disk: "Text", answer });
    await openFile("/docs/a.md");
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
      ? made === "null" && read === "/docs/a.md" && naming === null
      : made === JSON.stringify({ dir: "/docs" }) && read === "/docs/Untitled.rin" && naming === "Untitled";
    results.push(ok);
    console.log(ok ? `  ok  New Document in the Files panel, unsaved changes answered ${answer}` : `FAIL  New Document, ${answer} (${made} | ${read} | ${naming})`);
  }
  {
    // A folder's New Document, from its right click's menu, makes one there.
    await reloadApp({ disk: "Text" });
    await openFile("/docs/a.md");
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
      { path: "/docs/x/b.md", line: 3, text: "The Budget is set." },
      { path: "/docs/c.md", line: 1, text: "budget" },
    ]`);
    await openFile("/docs/a.md");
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
    const ok = asked === JSON.stringify({ dir: "/docs", query: "budget" }) && shown === "x/b.md:3* c.md:1"
      && read === "/docs/x/b.md" && sel === "18,24" && fromSelection === "Budget" && again === "Budget 2";
    results.push(ok);
    console.log(ok ? "  ok  Find in Folder lists the lines found and opens one at the text" : `FAIL  Find in Folder (${asked} | ${shown} | ${read} | ${sel} | ${fromSelection} | ${again})`);
  }
  {
    await reloadApp({ disk: "Text" });
    await evaluate(`window.__under =["/docs/a.md", "/docs/q4/report.md", "/docs/old/reports.rin", "/docs/plan.md"]`);
    await openFile("/docs/a.md");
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
    const ok = focused?.includes("quick-input") && shown === "q4/report.md* old/reports.rin" && read === "/docs/old/reports.rin" && closed
      && announced === "combobox,old/reports.rin,true,option";
    results.push(ok);
    console.log(ok ? "  ok  Quick Open finds a document by name and opens it" : `FAIL  Quick Open (${focused} | ${shown} | ${read} | ${closed} | ${announced})`);
  }
  {
    await reloadApp({ disk: "Chart: ![](img/a.png)", savePath: "/docs/site/page.html" });
    await openFile("/docs/notes/plan.md");
    await evaluate(`__listeners["menu"][0]({ payload: "export_html" })`);
    await sleep(100);
    const a = await evaluate("__args.write_file");
    const ok = a?.path === "/docs/site/page.html" && a.text.includes('<img src="../notes/img/a.png" alt="">');
    results.push(ok);
    console.log(ok ? "  ok  an exported page finds the document's images" : `FAIL  export HTML images (${a?.text?.match(/<img[^>]*>/)})`);
  }
  {
    await reloadApp();
    await load("---\nbibliography: refs.bib\ncitation-style: apa\n---\nAs @knuth shows.", 0);
    await evaluate(`__listeners["menu"][0]({ payload: "export_html" })`);
    await sleep(100);
    const asked = await evaluate("__args.format_citations");
    const a = await evaluate("__args.write_file");
    const ok = asked?.bibliography === "refs.bib" && asked.style === "apa" && asked.lang === "en"
      && JSON.stringify(asked.keys) === '["knuth"]'
      && a?.text.includes('As <span class="cite">[1]</span> shows.') && a.text.includes("<li>[1] knuth</li>");
    results.push(ok);
    console.log(ok ? "  ok  an exported page carries citations and the bibliography" : `FAIL  export HTML citations (${JSON.stringify(asked)} ${a?.text?.slice(-300)})`);
  }
  {
    await reloadApp();
    await load("---\nbibliography: refs.bib\n---\nAs @nobody shows.", 0);
    await evaluate(`__listeners["menu"][0]({ payload: "export_html" })`);
    await sleep(100);
    const wrote = await evaluate("__calls.includes('write_file')");
    results.push(!wrote);
    console.log(!wrote ? "  ok  an unknown citation stops the HTML export" : "FAIL  HTML export wrote despite an unknown key");
  }
  {
    // Its path, so images are found beside it.
    await reloadApp({ disk: "# Plan\n\nShip it.", savePath: "/docs/out/report.docx" });
    await openFile("/docs/notes/plan.md");
    await evaluate(`__listeners["menu"][0]({ payload: "export_docx" })`);
    await sleep(100);
    const a = await evaluate("__args.export_docx");
    const ok = a?.outPath === "/docs/out/report.docx" && a.markdown === "# Plan\n\nShip it."
      && a.docPath === "/docs/notes/plan.md";
    results.push(ok);
    console.log(ok ? "  ok  File > Export Word sends the document to be written" : `FAIL  export Word (${JSON.stringify(a)})`);
  }
  {
    await reloadApp({ disk: "# Plan\n\nShip it.", savePath: "/docs/out/plan.png" });
    await openFile("/docs/notes/plan.md");
    await evaluate(`__listeners["menu"][0]({ payload: "export_image" })`);
    await sleep(60);
    const working = await evaluate("document.querySelector('.status-msg').textContent");
    await sleep(200);
    const done = await evaluate("document.querySelector('.status-msg').textContent");
    const a = await evaluate("__args.export_png");
    const ok = a?.outPath === "/docs/out/plan.png" && a.markdown === "# Plan\n\nShip it."
      && a.docPath === "/docs/notes/plan.md" && working === "Exporting image…" && done === "Exported plan.png";
    results.push(ok);
    console.log(ok ? "  ok  File > Export Image sends the document to be drawn" : `FAIL  export image (${JSON.stringify(a)}, ${working}, ${done})`);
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
    await load("Let $\\frac{1}{2}$ and $\\foo$ and $x^2$.\n\n$$\n\\sum_{i=1}^{n} \\alpha_i\n$$", 0);
    await evaluate("wasmBindings.rinee_select(4, 4)");
    await evaluate(`__listeners["menu"][0]({ payload: "convert_latex" })`);
    await sleep(100);
    const one = await evaluate("wasmBindings.rinee_text()");
    const msg1 = await evaluate("document.querySelector('.status-msg').textContent");
    await evaluate("wasmBindings.rinee_select(29, 29)");
    await evaluate(`__listeners["menu"][0]({ payload: "convert_latex" })`);
    await sleep(100);
    const all = await evaluate("wasmBindings.rinee_text()");
    const msg2 = await evaluate("document.querySelector('.status-msg').textContent");
    const ok = one.startsWith("Let $frac(1, 2)$ and $\\foo$") && msg1 === "Converted 1 formula."
      && all === "Let $frac(1, 2)$ and $\\foo$ and $x^2$.\n\n$$\nsum_(i=1)^n alpha_i\n$$"
      && msg2 === "Converted 1 formula. Left as written: no Typst for \\foo.";
    results.push(ok);
    console.log(ok ? "  ok  Format > Convert LaTeX Math rewrites formulas as Typst" : `FAIL  convert LaTeX (${JSON.stringify([one, msg1, all, msg2])})`);
  }
  {
    await reloadApp();
    await load("See ", 4);
    await evaluate(`__listeners["menu"][0]({ payload: "paste_plain" })`);
    await sleep(100);
    const text = await evaluate("wasmBindings.rinee_text()");
    const ok = text === "See <b>bold</b> *as typed*";
    results.push(ok);
    console.log(ok ? "  ok  Paste as Plain Text pastes the clipboard's text as it is" : `FAIL  paste as plain text (${JSON.stringify(text)})`);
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

  console.log("help");
  {
    await reloadApp();
    await evaluate(`__listeners["menu"][0]({ payload: "help_guide" })`);
    await sleep(200);
    const text = await evaluate("wasmBindings.rinee_text()");
    const title = await evaluate("__args.set_title?.title ?? \"\"");
    const shown = await evaluate("document.querySelector('.editor').textContent.includes('Task time in seconds')");
    const ok = text.startsWith("---\ntitle: rinee Markdown guide") && shown && title === "Untitled — rinee";
    results.push(ok);
    console.log(ok ? "  ok  Help > Markdown Guide opens the guide, unsaved and unchanged" : `FAIL  guide (${title}, ${shown}, ${text.slice(0, 40)})`);
    if (process.env.GUIDE_SHOT) {
      const shot = await send("Page.captureScreenshot", { format: "png" });
      writeFileSync(process.env.GUIDE_SHOT, Buffer.from(shot.data, "base64"));
    }
  }

  {
    await reloadApp();
    await load("# One\n\nTwo is being written.\n\nThree", 10);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_focus_mode" })`);
    await sleep(400);
    // Blank lines between blocks are blocks of their own: look at those with text.
    const opacity = `[...document.querySelectorAll('.editor > .b')].filter(b => b.textContent.trim()).map(b => getComputedStyle(b).opacity).join()`;
    const on = await evaluate(opacity);
    const menu = await evaluate("JSON.stringify(__args.set_menu_checked)");
    if (process.env.FOCUS_SHOT) {
      const shot = await send("Page.captureScreenshot", { format: "png" });
      writeFileSync(process.env.FOCUS_SHOT, Buffer.from(shot.data, "base64"));
    }
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_focus_mode" })`);
    await sleep(400);
    const off = await evaluate(opacity);
    const ok = on === "0.3,1,0.3" && off === "1,1,1" && menu === '{"id":"toggle_focus_mode","checked":true}';
    results.push(ok);
    console.log(ok ? "  ok  focus mode fades all but the block being written" : `FAIL  focus mode (${on} / ${off} / ${menu})`);
  }

  {
    // Source mode shows every block's Markdown, wherever the caret is.
    await reloadApp();
    const src = "# One\n\nSome **bold** and $x$.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    await load(src, 0);
    const shown = "document.querySelector('.editor').innerText";
    const before = await evaluate(shown);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_source_mode" })`);
    await sleep(50);
    const source = await evaluate(shown);
    const menu = await evaluate("JSON.stringify(__args.set_menu_checked)");
    // Still an editor: typing goes where the caret is.
    await type("!");
    const typed = (await state()).text;
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_source_mode" })`);
    await sleep(50);
    const after = await evaluate(shown);
    const all = ["Some **bold** and $x$.", "| a | b |", "|---|---|"].every(t => source.includes(t));
    const ok = all && !before.includes("**") && !after.includes("**") && typed === "!" + src &&
      menu === '{"id":"toggle_source_mode","checked":true}';
    results.push(ok);
    console.log(ok ? "  ok  source mode shows all the Markdown" : `FAIL  source mode (${JSON.stringify(source)} / ${JSON.stringify(after)} / ${menu} / ${JSON.stringify(typed)})`);
  }

  {
    await reloadApp();
    const paras = Array.from({ length: 80 }, (_, i) => `Paragraph ${i + 1}.`).join("\n\n");
    const fromMiddle = `(() => {
      const r = getSelection().getRangeAt(0).getBoundingClientRect();
      const v = document.querySelector('.editor').parentElement.getBoundingClientRect();
      return Math.round((r.top + r.bottom) / 2 - (v.top + v.bottom) / 2);
    })()`;
    // Without the mode, typing only keeps the line in view.
    await load(paras, paras.indexOf("Paragraph 50.") + 9);
    await type("x");
    await sleep(100);
    const plain = await evaluate(fromMiddle);
    await load(paras, paras.indexOf("Paragraph 50.") + 9);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_typewriter_mode" })`);
    await type("x");
    await sleep(100);
    const offset = await evaluate(fromMiddle);
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_typewriter_mode" })`);
    const ok = Math.abs(offset) <= 12 && Math.abs(plain) > 100;
    results.push(ok);
    console.log(ok ? "  ok  typewriter mode keeps the typed line at the middle" : `FAIL  typewriter mode (caret ${offset}px from the middle; ${plain}px without it)`);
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

  await test("Format > Table inserts a column to type in", "| Tool | Time |\n|---|---|\n| Ours‸ | 1.2s |", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "table_column_after" })`);
    await type("x");
  }, "| Tool |     | Time |\n| ---- | --- | ---- |\n| Ours | x‸    | 1.2s |");
  await test("Format > Table inserts a row above", "| Tool | Time |\n|---|---|\n| Ours‸ | 1.2s |", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "table_row_above" })`);
    await type("New");
  }, "| Tool | Time |\n| ---- | ---- |\n| New‸     |      |\n| Ours | 1.2s |");
  await test("Format > Table deletes a column", "| Tool | Time |\n|---|---|\n| Ours‸ | 1.2s |\n| Other | 2.8s |", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "table_delete_column" })`);
  }, "| Time |\n| ---- |\n| ‸1.2s |\n| 2.8s |");
  await test("Format > Table aligns a column right", "| Tool | Time |\n|---|---|\n| Ours | 1.2s‸ |", async () => {
    await evaluate(`__listeners["menu"][0]({ payload: "table_align_right" })`);
  }, "| Tool | Time |\n| ---- | ---: |\n| Ours | ‸1.2s |");

  console.log("auto save");
  {
    await reloadApp({ disk: "draft" });
    await openFile("/docs/auto.md");
    await evaluate("wasmBindings.rinee_select(5, 5)");
    await type("!");
    await sleep(2600);
    const before = await evaluate("__calls.filter(c => c === 'write_file').length");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_auto_save" })`);
    await type("?");
    await sleep(2600);
    const a = await evaluate("__args.write_file");
    await evaluate(`__listeners["menu"][0]({ payload: "toggle_auto_save" })`);
    const ok = before === 0 && a?.path === "/docs/auto.md" && a.text === "draft!?";
    results.push(ok);
    console.log(ok ? "  ok  auto save saves a document after a pause, only when on" : `FAIL  auto save (${before}, ${JSON.stringify(a)})`);
  }
  {
    await reloadApp({ disk: "draft", writeError: true });
    await openFile("/docs/auto.md");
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
    await openFile("/docs/a.md");
    const opened = await evaluate("__args.add_recent?.path");
    await evaluate(`__listeners["menu"][0]({ payload: "save_as" })`);
    await sleep(150);
    const saved = await evaluate("__args.add_recent?.path");
    const ok = opened === "/docs/a.md" && saved === "/docs/report.md";
    results.push(ok);
    console.log(ok ? "  ok  opened and saved documents are remembered" : `FAIL  opened and saved documents are remembered (${opened}, ${saved})`);
  }

  if (process.env.SCREENSHOT) {
    const sample = `---\ntitle: Benchmark\n---\n# Summary\n\nOur add-in was {green}**fastest**{/} on 4 of 5 tasks (see @tbl-speed), with ==no corruption==.\n\n::: tip Recommendation\nShip it to the pilot group.\n:::\n\n| Tool | Word | Excel |\n|:--|--:|--:|\n| Ours | {bg:#d4f7d4}1.2s{/} | 0.9s |\n| Other | 2.8s | 1.4s |\n: Task time {#tbl-speed}\n\nInline $x^2$ and code \`fn()\`, a [link](https://x.y).\n\n- [x] Word\n- [ ] Excel\n\n1. one\n2. two\n\n> A quote.\n\n\`\`\`rust\nfn main() {}\n\`\`\`\n\n---\n\nEnd.`;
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
