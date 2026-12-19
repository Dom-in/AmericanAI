// i18n check: finds user-visible English left as literals in .tsx files (JSX text, and
// aria-label / title / placeholder / alt attributes). Text should come from t("ns.key").
//
// Run: pnpm lint:i18n                    summary per folder
//      pnpm lint:i18n -- --list          every finding, file:line
//      pnpm lint:i18n -- features/home   only paths containing this text (any number)
//      pnpm lint:i18n -- --strict        exit 1 when anything is found
// A line can opt out with a trailing comment: // i18n-ignore
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const root = join(import.meta.dirname, "..", "src");
const args = process.argv.slice(2);
const list = args.includes("--list");
const strict = args.includes("--strict");
const filters = args.filter((a) => !a.startsWith("--")).map((a) => a.replaceAll("\\", "/").replace(/^src\//, ""));

function walk(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? walk(path) : [path];
  });
}

const hasWords = (s) => /[A-Za-z]{2,}/.test(s);
// Not translated: the brand, key names and commands shown as code.
const KEEP = new Set(["AmericanAI", "Ctrl+K", "Alt+A", "pnpm tauri dev", "apps/desktop"]);
// JSX text: between a tag's ">" and the next "<" or "{". The ">" must not be part of "=>" or "->".
const JSX_TEXT = /(?<![=\-])>([^<>{}]+?)(?=<|\{)/g;
const ATTR = /\b(aria-label|title|placeholder|alt)=(?:"([^"]*)"|'([^']*)'|\{\s*["'`]([^"'`]*)["'`]\s*\})/g;

const findings = [];
for (const path of walk(root)) {
  const file = relative(root, path).replaceAll("\\", "/");
  if (!file.endsWith(".tsx") || /\.test\.tsx$/.test(file)) continue;
  if (filters.length && !filters.some((f) => file.includes(f))) continue;
  const source = readFileSync(path, "utf8");
  const lines = source.split("\n");
  const lineAt = (index) => source.slice(0, index).split("\n").length;
  const ignored = (line) => /i18n-ignore/.test(lines[line - 1] ?? "");

  for (const m of source.matchAll(JSX_TEXT)) {
    const text = m[1].replace(/\s+/g, " ").trim();
    if (!text || !hasWords(text)) continue;
    // Code, not text: generics, comparisons and the like.
    if (KEEP.has(text) || /[;=()&|`]|^:|\$\{|^\w+(\.\w+)+$|^[A-Z]\w*(\[\])?$/.test(text)) continue;
    const line = lineAt(m.index + m[0].indexOf(m[1]) + (m[1].length - m[1].trimStart().length));
    if (ignored(line)) continue;
    findings.push({ file, line, kind: "text", text });
  }
  for (const m of source.matchAll(ATTR)) {
    const text = (m[2] ?? m[3] ?? m[4] ?? "").trim();
    if (!hasWords(text) || KEEP.has(text) || /^\$\{[^}]*\}(\W*\$\{[^}]*\})*\W*$/.test(text)) continue;
    // Example paths and URLs are not language.
    if (/^([A-Za-z]:\\|\\\\|~?\/|https?:\/\/)\S*$/.test(text)) continue;
    const line = lineAt(m.index);
    if (ignored(line)) continue;
    findings.push({ file, line, kind: m[1], text });
  }
}

const byFolder = new Map();
for (const f of findings) {
  const parts = f.file.split("/");
  const folder = parts.length > 2 ? parts.slice(0, 2).join("/") : parts[0];
  byFolder.set(folder, (byFolder.get(folder) ?? 0) + 1);
}

if (list) for (const f of findings) console.log(`${f.file}:${f.line}  ${f.kind}: ${f.text.slice(0, 80)}`);
if (findings.length === 0) {
  console.log("i18n check passed: no literal UI text found.");
} else {
  console.log(`\ni18n check: ${findings.length} literal UI text(s) by folder:`);
  for (const [folder, n] of [...byFolder].sort((a, b) => b[1] - a[1])) console.log(`  ${String(n).padStart(5)}  ${folder}`);
  if (!list) console.log("\nAdd --list for file:line details, or a path to narrow the scan.");
}
if (strict && findings.length) process.exit(1);
