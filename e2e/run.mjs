// End-to-end tests for the editing surface, driving headless Chrome over
// the DevTools protocol (no dependencies; needs Node 22+).
//
//   trunk serve            # in one terminal
//   node e2e/run.mjs       # in another
//
// Environment: RINEE_URL (default http://127.0.0.1:1420), CHROME (path to
// the Chrome binary), SCREENSHOT (path to save a screenshot of the sample).

import { spawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const URL_ = process.env.RINEE_URL ?? "http://127.0.0.1:1420";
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
};

async function key(name, { shift = false, alt = false } = {}) {
  const k = KEYS[name];
  const modifiers = (shift ? 8 : 0) | (alt ? 1 : 0);
  const base = { key: name, code: k.code, windowsVirtualKeyCode: k.keyCode, modifiers };
  await send("Input.dispatchKeyEvent", { type: "keyDown", ...base, text: shift && name === "Enter" ? "\r" : k.text });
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

async function load(text, caret = text.length) {
  await evaluate(`wasmBindings.rinee_load(${JSON.stringify(text)})`);
  await evaluate(`wasmBindings.rinee_select(${caret}, ${caret})`);
  await sleep(30);
}

/** Text with `‸` (or `|` when there is no `‸`) marking the caret, e.g.
 * "ab|c"; the caret is returned as a UTF-8 offset. */
function parse(marked) {
  const m = marked.includes("‸") ? "‸" : "|";
  const i = marked.indexOf(m);
  return { text: marked.replace(m, ""), caret: Buffer.byteLength(marked.slice(0, i)) };
}

/** Shows a UTF-8 caret offset in text. */
function mark(text, caret, marker = "|") {
  const bytes = Buffer.from(text);
  return bytes.subarray(0, caret).toString() + marker + bytes.subarray(caret).toString();
}

const results = [];
async function test(name, start, steps, expected) {
  const s = parse(start);
  await load(s.text, s.caret);
  let error = null;
  try {
    await steps();
  } catch (e) {
    error = e;
  }
  await sleep(30);
  const got = await state();
  const exp = parse(expected);
  const ok = !error && got.text === exp.text && got.sel[0] === exp.caret && got.sel[1] === exp.caret;
  results.push(ok);
  if (ok) {
    console.log(`  ok  ${name}`);
  } else {
    const shown = mark(got.text, got.sel[1], expected.includes("‸") ? "‸" : "|");
    console.log(`FAIL  ${name}\n      expected ${JSON.stringify(expected)}\n      got      ${JSON.stringify(shown)} sel=${got.sel}${error ? `\n      error ${error.message}` : ""}`);
  }
}

try {
  await send("Page.enable");
  await send("Runtime.enable");
  await send("Page.navigate", { url: URL_ });
  for (let i = 0; i < 100; i++) {
    const ready = await evaluate("typeof wasmBindings !== 'undefined' && !!document.querySelector('.editor .b')").catch(() => false);
    if (ready) break;
    await sleep(100);
  }
  await evaluate("document.querySelector('.editor').focus()");

  console.log("typing");
  await test("types into an empty document", "|", () => type("hello"), "hello|");
  await test("types unicode", "|", () => type("héllo 世界 😀"), "héllo 世界 😀|");
  await test("types inside a word", "ab|cd", () => type("X"), "abX|cd");
  await test("types after bold", "a **b**|", () => type("c"), "a **b**c|");
  await test("types inside bold", "a **b|**", () => type("c"), "a **bc|**");
  await test("backspace", "abc|", () => key("Backspace"), "ab|");
  await test("backspace emoji", "a😀|", () => key("Backspace"), "a|");
  await test("delete forward", "a|bc", () => key("Delete"), "a|c");

  console.log("enter");
  await test("enter makes a paragraph", "one|", () => key("Enter"), "one\n\n|");
  await test("enter then type", "one|", async () => { await key("Enter"); await type("two"); }, "one\n\ntwo|");
  await test("enter continues a list", "- a|", async () => { await key("Enter"); await type("b"); }, "- a\n- b|");
  await test("enter ends an empty item", "- a\n- |", () => key("Enter"), "- a\n|");
  await test("enter numbers items", "1. a|", async () => { await key("Enter"); await type("b"); }, "1. a\n2. b|");
  await test("shift+enter breaks a line", "a|", () => key("Enter", { shift: true }), "a\\\n|");
  await test("enter in code", "```\nx|\n```", async () => { await key("Enter"); await type("y"); }, "```\nx\ny|\n```");

  console.log("lists");
  await test("tab indents an item", "- a\n- b|", () => key("Tab"), "- a\n  - b|");
  await test("shift+tab outdents", "- a\n  - b|", () => key("Tab", { shift: true }), "- a\n- b|");

  console.log("caret movement");
  await test("left over hidden markers", "**ab**|", async () => { await key("ArrowLeft"); await type("X"); }, "**ab*X|*");
  await test("left into bold stops outside its markers", "x **ab** y|", async () => { for (let i = 0; i < 2; i++) await key("ArrowLeft"); await type("Z"); }, "x **ab**Z| y");
  await test("right into bold stops outside its markers", "x| **ab** y", async () => { await key("ArrowRight"); await type("Z"); }, "x Z|**ab** y");
  await test("right walks through revealed markers", "x| **ab** y", async () => { for (let i = 0; i < 3; i++) await key("ArrowRight"); await type("Z"); }, "x **Z|ab** y");
  await test("down to next paragraph", "ab|\n\ncd", async () => { await key("ArrowDown"); await key("ArrowDown"); await type("X"); }, "ab\n\ncdX|");
  await test("up to blank line", "ab\n\ncd|", async () => { await key("ArrowUp"); await type("X"); }, "ab\nX|\ncd");

  console.log("formatting");
  await test("undo typing", "|", async () => { await type("abc"); await evaluate("document.execCommand('undo')"); }, "abc|");

  console.log("blocks");
  await test("types in heading", "# Ti|", () => type("tle"), "# Title|");
  await test("types after math", "$x$|", () => type(" y"), "$x$ y|");
  await test("types in table source", "| a |\n|---|\n| 1‸ |", () => type("2"), "| a |\n|---|\n| 12‸ |");
  await test("types in callout", "::: note\nab|\n:::", () => type("c"), "::: note\nabc|\n:::");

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
  await sleep(200);
  rmSync(profile, { recursive: true, force: true });
}

const failed = results.filter((r) => !r).length;
console.log(`\n${results.length - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);
