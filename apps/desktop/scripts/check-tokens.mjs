// Design-token check: colours, font sizes and durations are defined once, in
// src/styles/tokens.css. Fails when another stylesheet or a component hard-codes one.
// The shell and component stylesheets are held to more: font weights and line heights too.
// Run: pnpm lint:tokens
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";

const root = join(import.meta.dirname, "..", "src");
const RULES = [
  { name: "hex colour", test: /#[0-9a-fA-F]{3,8}\b/ },
  { name: "rgb()/hsl() colour", test: /\b(?:rgb|hsl)a?\(/ },
  { name: "raw font-size", test: /font-size:\s*\d+(?:\.\d+)?px/ },
  { name: "raw duration", test: /(?:transition|animation)[^;]*?\b\d+(?:\.\d+)?m?s\b/ },
];
// Stylesheets that must also take font weights and pixel line heights from tokens. A feature
// stylesheet joins this list once it has moved to --w-* and --lh-*.
const STRICT = new Set(["styles/base.css", "styles/shell.css", "styles/components.css", "styles/home.css"]);
const STRICT_RULES = [
  { name: "raw font-weight", test: /font-weight:\s*\d/ },
  { name: "raw line-height", test: /line-height:\s*\d+(?:\.\d+)?px/ },
];
// Deliberate exceptions, each with its reason.
const ALLOW = [
  { file: "components/Logo.tsx", test: /fill=|stroke=/, why: "the brand mark keeps its own colours in both themes" },
  { file: "styles/base.css", test: /0\.001ms/, why: "reduced-motion override" },
  { file: "styles/components.css", test: /loader-in 1ms/, why: "zero-length appear step after --delay-loading" },
  { file: "styles/components.css", test: /(?:spin|pulse) [\d.]+s/, why: "continuous progress indicators, not transitions" },
  { file: "styles/shell.css", test: /rgb\(255 255 255 \/ 0\.\d+\)/, why: "white wash on the solid danger banner" },
];

function walk(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? walk(path) : [path];
  });
}

const problems = [];
for (const path of walk(root)) {
  const file = relative(root, path).replaceAll("\\", "/");
  const isCss = file.endsWith(".css");
  if (file === "styles/tokens.css" || file.endsWith(".test.ts") || !(isCss || file.endsWith(".tsx"))) continue;
  readFileSync(path, "utf8")
    .split("\n")
    .forEach((line, i) => {
      for (const rule of STRICT.has(file) ? [...RULES, ...STRICT_RULES] : RULES) {
        // In components only colour literals are checked (ids and text contain digits and units).
        if (!isCss && !rule.name.includes("colour")) continue;
        if (!rule.test.test(line)) continue;
        if (!isCss && rule.name === "hex colour" && !/["'`]#[0-9a-fA-F]{3,8}["'`]/.test(line)) continue;
        if (ALLOW.some((a) => a.file === file && a.test.test(line))) continue;
        problems.push(`${file}:${i + 1}  ${rule.name}: ${line.trim()}`);
      }
    });
}

// Status colours never follow the accent: "working" in amber would read as a warning.
readFileSync(join(root, "styles", "tokens.css"), "utf8")
  .split("\n")
  .forEach((line, i) => {
    if (/--(?:info|ok|warn|danger)(?:-[a-z]+)?\s*:.*var\(--accent/.test(line)) problems.push(`styles/tokens.css:${i + 1}  status colour from the accent: ${line.trim()}`);
  });

if (problems.length > 0) {
  console.error(`Design-token check failed (${problems.length}). Use a token from styles/tokens.css, or add one there.\n`);
  console.error(problems.join("\n"));
  process.exit(1);
}
console.log("Design-token check passed.");
