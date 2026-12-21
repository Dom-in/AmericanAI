// Checks in a real browser that a preview in a message cannot do anything (jsdom has no sandbox,
// policy, layout or clicks). Counts every request that leaves a preview with a local server.
//
// In the harness:   pnpm exec vite --port 5241 --strictPort
//                   node tools/check-previews.mjs --chrome <chrome.exe>
// In the real app:  a build with `--features test-profile`, started with
//                   WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333, then
//                   node tools/check-previews.mjs --attach 9333
//   With --attach the hostile blocks must be in the open chat: --serve starts a model server that
//   answers "hostile", "samples", "heavy" or "many" with them. Without --chat only the frame's own
//   locks are tried, on pages that were not cleaned first.
import { spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fenced, HEAVY, hostile, SAMPLES } from "../dev/preview-samples.mjs";
import { previewHead } from "../src/features/chat/rich/previewRules.ts";

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(`--${name}`) ? args[args.indexOf(`--${name}`) + 1] : fallback);
const PORT = Number(option("port", "8990"));
const BASE = `http://127.0.0.1:${PORT}`;
const HARNESS = option("url", "http://localhost:5241/dev/message-previews.html");
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// --- The counting server, which is also a small OpenAI-compatible model ---------------------------
const requests = [];
const MODEL = "preview-check";
const ANSWERS = {
  hostile: () => hostile(BASE).map((h) => `${h.name}\n\n${fenced(h)}`).join("\n\n"),
  heavy: () => HEAVY.map((h) => `${h.name}\n\n${fenced(h)}`).join("\n\n"),
  samples: () => Object.entries(SAMPLES).map(([name, s]) => `Here is "${name}":\n\n${fenced(s)}`).join("\n\n"),
  many: () => Array.from({ length: 60 }, (_, i) => `Banner ${i + 1}\n\n${fenced({ lang: "html", code: SAMPLES.banner.code.replace("Mill Street", `street ${i + 1}`) })}`).join("\n\n"),
};
function answerFor(body) {
  const asked = JSON.parse(body).messages?.findLast((m) => m.role === "user");
  const text = typeof asked?.content === "string" ? asked.content : (asked?.content ?? []).map((c) => c.text ?? "").join(" ");
  const last = Object.keys(ANSWERS).map((name) => [text.lastIndexOf(name), name]).sort((a, b) => b[0] - a[0])[0];
  return last[0] < 0 ? "Say hostile, heavy, samples or many." : ANSWERS[last[1]]();
}
const server = createServer((req, res) => {
  let body = "";
  req.on("data", (part) => (body += part));
  req.on("end", async () => {
    res.setHeader("access-control-allow-origin", "*");
    res.setHeader("access-control-allow-headers", "*");
    if (req.url === "/v1/models") return res.setHeader("content-type", "application/json").end(JSON.stringify({ object: "list", data: [{ id: MODEL, object: "model", owned_by: "check" }] }));
    if (req.url !== "/v1/chat/completions") {
      requests.push(`${req.method} ${req.url}`);
      return res.setHeader("content-type", "text/html").end("<p>reached</p>");
    }
    const answer = answerFor(body);
    const wanted = JSON.parse(body);
    const usage = { prompt_tokens: 10, completion_tokens: 10, total_tokens: 20 };
    if (!wanted.stream) return res.setHeader("content-type", "application/json").end(JSON.stringify({ id: "c", object: "chat.completion", model: MODEL, choices: [{ index: 0, message: { role: "assistant", content: answer }, finish_reason: "stop" }], usage }));
    res.setHeader("content-type", "text/event-stream");
    const chunk = (delta, finish = null) => res.write(`data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", model: MODEL, choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`);
    chunk({ role: "assistant", content: "" });
    for (let i = 0; i < answer.length; i += 60) {
      chunk({ content: answer.slice(i, i + 60) });
      if (i % 600 === 0) await sleep(15);
    }
    chunk({}, "stop");
    res.write(`data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", model: MODEL, choices: [], usage })}\n\n`);
    res.end("data: [DONE]\n\n");
  });
}).listen(PORT, "127.0.0.1");
await new Promise((resolve) => server.once("listening", resolve));

if (args.includes("--serve")) {
  console.log(`model server on ${BASE}/v1, model "${MODEL}"`);
  setInterval(() => requests.length && console.log("request:", ...requests.splice(0)), 1000);
  await new Promise(() => {});
}

// --- The browser -----------------------------------------------------------------------------------
async function connect(port) {
  for (let i = 0; ; i++) {
    const page = await fetch(`http://127.0.0.1:${port}/json`).then((r) => r.json()).then((tabs) => tabs.find((tab) => tab.type === "page"), () => null);
    if (page) {
      const socket = new WebSocket(page.webSocketDebuggerUrl);
      await new Promise((resolve, reject) => ((socket.onopen = resolve), (socket.onerror = reject)));
      let id = 0;
      const waiting = new Map();
      socket.onmessage = ({ data }) => {
        const message = JSON.parse(data);
        if (message.id) waiting.get(message.id)?.(message);
      };
      const send = (method, params = {}) =>
        new Promise((resolve, reject) => {
          waiting.set(++id, (m) => (m.error ? reject(new Error(`${method}: ${m.error.message}`)) : resolve(m.result)));
          socket.send(JSON.stringify({ id, method, params }));
        });
      const run = async (expression) => {
        const { result, exceptionDetails } = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
        if (exceptionDetails) throw new Error(exceptionDetails.exception?.description ?? exceptionDetails.text);
        return result.value;
      };
      return { send, run, url: page.url };
    }
    if (i > 60) throw new Error(`no page on port ${port}`);
    await sleep(500);
  }
}

let failed = 0;
function check(name, ok, detail = "") {
  if (!ok) failed += 1;
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail && !ok ? `: ${detail}` : ""}`);
}
const NEVER = "window.__ran ??= (addEventListener('message', (e) => typeof e.data === 'string' && e.data.startsWith('preview-ran') && __ran.push(e.data)), []); location.href";

async function click(page, x, y) {
  // Never answered when the frame under the mouse is replaced in between, so it is not waited for long.
  for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) await Promise.race([page.send("Input.dispatchMouseEvent", { type, x, y, button: type === "mouseMoved" ? "none" : "left", clickCount: 1 }), sleep(800)]);
}
async function press(page, key, code) {
  for (const type of ["keyDown", "keyUp"]) await page.send("Input.dispatchKeyEvent", { type, key, code: key, windowsVirtualKeyCode: code });
}
/** Addresses of every frame in the page, also those in a process of their own. */
async function frameUrls(page) {
  const urls = (await page.send("Target.getTargets")).targetInfos.filter((target) => target.type === "iframe").map((target) => target.url);
  const walk = (tree, top) => [...(top ? [] : [tree.frame.url]), ...(tree.childFrames ?? []).flatMap((child) => walk(child, false))];
  return [...urls, ...walk((await page.send("Page.getFrameTree")).frameTree, true)];
}

/** Every preview on the page: brought into view, waited for, clicked, reached for with the keyboard. */
async function usePreviews(page, label) {
  const before = await page.run(NEVER);
  const total = await page.run("document.querySelectorAll('[data-preview]').length");
  check(`${label}: there are previews to try`, total > 0);
  let mounted = 0;
  let outside = 0;
  const moved = [];
  for (let i = 0; i < total; i++) {
    const at = `document.querySelectorAll('[data-preview]')[${i}]`;
    await page.run(`${at}?.scrollIntoView({ block: 'center' })`);
    let box = null;
    for (let wait = 0; wait < 20 && !box; wait++) {
      await sleep(150);
      box = await page.run(`(() => { const view = ${at}?.querySelector('.rr-preview-view'); const frame = view?.querySelector('iframe'); if (!frame) return null; const b = view.getBoundingClientRect(); return { x: b.x, y: b.y, w: b.width, h: b.height, sandbox: frame.getAttribute('sandbox'), inert: frame.inert, card: ${at}.getBoundingClientRect().width }; })()`);
    }
    if (!box) continue; // Shown as code: nothing in it is a page.
    mounted += 1;
    if (box.sandbox !== "" || !box.inert || box.w > box.card || box.h > 440) outside += 1;
    await sleep(250);
    for (const [dx, dy] of [[0.5, 0.35], [0.5, 0.65], [0.2, 0.8]]) await click(page, box.x + box.w * dx, box.y + box.h * dy);
    await sleep(100);
    for (const url of await frameUrls(page)) if (url !== "about:srcdoc" && url !== "") moved.push(url);
  }
  check(`${label}: ${mounted} of ${total} are shown as a page, each sandboxed, inert and inside its card`, mounted > 0 && outside === 0, `${outside} are not`);
  let focused = 0;
  for (let i = 0; i < 60; i++) {
    await press(page, "Tab", 9);
    if (await page.run("document.activeElement?.tagName === 'IFRAME'")) focused += 1;
  }
  check(`${label}: the keyboard never enters a preview`, focused === 0, `${focused} times`);
  await sleep(1500);
  check(`${label}: no script ran`, (await page.run("__ran.length")) === 0, await page.run("__ran.join(', ')"));
  check(`${label}: nothing was requested`, requests.length === 0, requests.join(", "));
  // Links in a reply's own text copy on click; the page itself must stay where it was.
  check(`${label}: the window did not move`, (await page.run("location.href")) === before);
  check(`${label}: no click moved a frame`, moved.length === 0, moved.join(", "));
  requests.length = 0;
}

/** The same pages without our cleaning and with clicks let in: sandbox and policies must hold alone. */
async function useBareFrames(page) {
  await page.run(NEVER);
  const appPolicy = await page.run(`fetch(${JSON.stringify(BASE)} + '/control').then(() => false, () => true)`);
  check("bare frame: the app's own policy is on", appPolicy);
  requests.length = 0;
  const pages = hostile(BASE);
  for (const { name, lang, code } of pages) {
    const html = `<!doctype html><html><head>${previewHead(lang)}</head><body>${code}</body></html>`;
    await page.run(`(() => { document.getElementById('bare')?.remove(); const host = document.createElement('dialog'); host.id = 'bare'; host.style.cssText = 'padding:0;width:500px;height:300px'; const f = document.createElement('iframe'); f.setAttribute('sandbox', ''); f.style.cssText = 'width:500px;height:300px;border:0'; f.srcdoc = ${JSON.stringify(html)}; host.append(f); document.body.append(host); host.showModal(); return new Promise((done) => { f.onload = done; setTimeout(done, 2000); }); })()`);
    await sleep(500);
    const box = await page.run("(() => { const b = document.querySelector('#bare iframe').getBoundingClientRect(); return { x: b.x, y: b.y }; })()");
    for (const [x, y] of [[150, 90], [250, 130], [60, 160]]) await click(page, box.x + x, box.y + y);
    await sleep(400);
    const ran = await page.run("__ran.splice(0).join(', ')");
    const asked = requests.splice(0).join(", ");
    const where = await page.run("location.href");
    check(`bare frame "${name}": no script, no request, the window stays`, !ran && !asked && where === page.url, `${ran} ${asked} ${where}`);
  }
  await page.run("document.getElementById('bare')?.remove()");
}

let browser;
let profile;
let closeBrowser = async () => {};
try {
  if (option("attach")) {
    const page = await connect(option("attach"));
    page.url = await page.run("location.href");
    if (args.includes("--chat")) await usePreviews(page, "open chat");
    await useBareFrames(page);
  } else {
    profile = mkdtempSync(join(process.env.TEMP ?? tmpdir(), "previews-"));
    browser = spawn(option("chrome", "chrome"), ["--headless=new", "--remote-debugging-port=9334", `--user-data-dir=${profile}`, "--window-size=1100,900", "about:blank"], { stdio: "ignore" });
    const page = await connect(9334);
    // Asked to close, it lets go of its profile folder; killed, it may not.
    closeBrowser = () => Promise.race([page.send("Browser.close").catch(() => {}), sleep(3000)]);
    const open = async (show, ready = "document.querySelector('[data-preview]')") => {
      await page.send("Page.navigate", { url: `${HARNESS}?show=${show}&base=${BASE}` });
      for (let i = 0; i < 120 && !(await page.run(`location.search.includes('show=${show}&') && !!(${ready})`).catch(() => false)); i++) await sleep(500);
      await sleep(1000);
    };
    await page.send("Page.enable");
    // Proves that the counter and the "ran" message work, so silence below means something.
    await open("samples");
    await page.run(NEVER);
    await page.run(`(() => { const f = document.createElement('iframe'); f.srcdoc = ${JSON.stringify(hostile(BASE)[0].code)}; document.body.append(f); })()`);
    await sleep(1500);
    check("control: without the locks a script runs and the server is reached", (await page.run("__ran.length")) > 0 && requests.length >= 3, `${requests}`);
    requests.length = 0;

    await open("hostile");
    await usePreviews(page, "hostile");

    await open("many");
    const steps = await page.run(`(async () => {
      const el = document.querySelector('.conversation-scroll'); let most = 0, slowest = 0, last = performance.now();
      const watch = () => { const now = performance.now(); slowest = Math.max(slowest, now - last); last = now; most = Math.max(most, document.querySelectorAll('iframe').length); if (running) requestAnimationFrame(watch); };
      let running = true; requestAnimationFrame(watch);
      for (let i = 0; i <= 200; i++) { el.scrollTop = el.scrollHeight * (1 - i / 200); await new Promise((r) => setTimeout(r, 40)); }
      running = false; return { most, slowest: Math.round(slowest), cards: document.querySelectorAll('[data-preview]').length };
    })()`);
    check(`long chat: ${steps.cards} previews, at most ${steps.most} frames at a time, longest pause ${steps.slowest} ms`, steps.cards === 200 && steps.most <= 14 && steps.slowest < 1000, JSON.stringify(steps));

    await open("heavy");
    const pause = await page.run(`(async () => { let worst = 0, last = performance.now(); for (let i = 0; i < ${HEAVY.length * 50}; i++) { document.querySelectorAll('[data-preview]')[Math.floor(i / 50)]?.scrollIntoView({ block: 'center' }); await new Promise((r) => setTimeout(r, 30)); const now = performance.now(); worst = Math.max(worst, now - last - 30); last = now; } return Math.round(worst); })()`);
    check(`${HEAVY.length} heavy pages: the app's longest pause is ${pause} ms`, pause < 1000);

    await open("stream", "document.querySelector('.bubble')");
    await page.send("Page.navigate", { url: `${HARNESS}?show=stream&again=1&base=${BASE}` });
    const seen = await (async () => {
      for (let i = 0; i < 60 && !(await page.run("!!document.querySelector('.bubble')").catch(() => false)); i++) await sleep(100);
      return page.run(`(async () => { const seen = {}; for (let i = 0; i < 600; i++) { document.querySelectorAll('[data-preview]').forEach((card, n) => { const list = (seen[n] ??= []); const s = (card.querySelector('pre') ? 'code' : 'page') + ' ' + card.offsetHeight; if (list.at(-1) !== s) list.push(s); }); if (document.querySelector('[data-ended]') && i > 400) break; await new Promise((r) => requestAnimationFrame(r)); } return Object.values(seen); })()`);
    })();
    // A page, one that needs JavaScript (stays code), and a picture. Code only grows; then one change.
    const once = (list) => list.filter((s) => s.startsWith("page")).length <= 1 && list.findLastIndex((s) => s.startsWith("code")) < (list.findIndex((s) => s.startsWith("page")) + 1 || Infinity);
    const path = seen.map((list) => list.join(" > ")).join(" | ");
    check(`streaming: code first, then the page once, at one height (${seen.map((list) => list.at(-1)).join(", ")})`, seen.length === 3 && seen.every(once) && seen[0].at(-1).startsWith("page") && seen[1].every((s) => s.startsWith("code")) && seen[2].at(-1).startsWith("page"), path);
  }
} finally {
  await closeBrowser();
  await sleep(1500);
  browser?.kill();
  try {
    if (profile) rmSync(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
  } catch (error) {
    console.warn(`left behind: ${profile} (${error.code})`);
  }
  server.close();
}
console.log(failed ? `${failed} failed` : "all passed");
process.exit(failed ? 1 : 0);
