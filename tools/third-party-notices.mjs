// Collects the licences of all software inside the AmericanAI installer.
//
//   node tools/third-party-notices.mjs                      writes the file the app shows
//   node tools/third-party-notices.mjs --check [part ...]   checks the licences, writes nothing
//
// Parts: workspace (root Cargo.lock), app (apps/desktop/src-tauri/Cargo.lock), npm. Default: all.
// Needs cargo and an installed apps/desktop/node_modules, nothing else. `pnpm tauri build` runs it
// first (beforeBuildCommand), so every installer carries a file made from exactly its own packages.
//
// Fails when a package has no licence, one that is not in licences/rule.mjs, or no licence text.
// It lists a little more than is shipped (compile-time macros, type packages), never less.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync, realpathSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative } from "node:path";
import { judge } from "./licences/rule.mjs";

const ROOT = join(import.meta.dirname, "..");
const DESKTOP = join(ROOT, "apps", "desktop");
const OUT = join(DESKTOP, "src", "features", "about", "third-party.generated.json");
const TARGET = "x86_64-pc-windows-msvc";
const MANIFESTS = { workspace: join(ROOT, "Cargo.toml"), app: join(DESKTOP, "src-tauri", "Cargo.toml") };

/** Packages whose own files say less than we need. Each entry was checked by a person. */
const KNOWN = {
  // No "license" in package.json; its licence file is the MIT licence.
  "npm khroma": { licence: "MIT", proof: /^The MIT License \(MIT\)/ },
  // The npm package holds generated JavaScript; this is the source it was made from.
  "npm elkjs": { url: (version) => `https://github.com/kieler/elkjs/tree/${version}` },
};

const standardText = (name) => readFileSync(join(import.meta.dirname, "licences", "texts", `${name}.txt`), "utf8");

// --- Licence files -------------------------------------------------------------------------------
const LICENCE_FILE = /^(?:licen[cs]es?|copying|notices?|unlicen[cs]e|copyright|third.?party.?(?:notices?|licen[cs]es?))(?:[-._ ].*)?$/i;
const CODE_FILE = /\.(?:rs|[cm]?[jt]sx?|json|toml|py|go|c|cc|h|map|css|ya?ml)$/i;

/** Every licence file of a package, also of code it carries from others, nearest first. */
export function licenceFiles(dir) {
  const found = [];
  const walk = (folder, inLicences) => {
    for (const entry of readdirSync(folder, { withFileTypes: true })) {
      const path = join(folder, entry.name);
      if (entry.isDirectory()) {
        if (entry.name !== "node_modules") walk(path, /^licen[cs]es$/i.test(entry.name));
      } else if (!CODE_FILE.test(entry.name) && (inLicences || LICENCE_FILE.test(entry.name))) found.push(path);
    }
  };
  walk(dir, false);
  const depth = (path) => path.split(/[\\/]/).length;
  return found.sort((a, b) => depth(a) - depth(b) || (a < b ? -1 : 1));
}

const readText = (path) => readFileSync(path, "utf8").replace(/^\uFEFF/, "").replaceAll("\r\n", "\n").trim();

/** MPL-2.0 files can opt out of the GPL family. Licence files quote the sentence, so they do not count. */
function optsOutOfGpl(dir) {
  const notes = new Set(licenceFiles(dir));
  return readdirSync(dir, { recursive: true, withFileTypes: true }).some((entry) => {
    const path = join(entry.parentPath, entry.name);
    return entry.isFile() && !notes.has(path) && /Incompatible\s+With\s+Secondary\s+Licenses/i.test(readFileSync(path, "latin1"));
  });
}

// --- Packages ------------------------------------------------------------------------------------
/** The outside crates a manifest's own crates need when running on Windows. */
function crates(manifest) {
  const args = ["metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET, "--manifest-path", manifest];
  const meta = JSON.parse(execFileSync("cargo", args, { cwd: dirname(manifest), maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] }));
  const nodes = new Map(meta.resolve.nodes.map((node) => [node.id, node]));
  const seen = new Set(meta.workspace_members);
  const queue = [...seen];
  for (const id of queue) {
    for (const dep of nodes.get(id).deps) {
      if (seen.has(dep.pkg) || !dep.dep_kinds.some((kind) => kind.kind === null)) continue;
      seen.add(dep.pkg);
      queue.push(dep.pkg);
    }
  }
  return meta.packages
    .filter((p) => seen.has(p.id) && p.source !== null)
    .map((p) => ({
      from: "Rust",
      name: p.name,
      version: p.version,
      licence: p.license,
      dir: dirname(p.manifest_path),
      authors: p.authors,
      url: `https://crates.io/crates/${p.name}/${p.version}`,
    }));
}

/** The npm packages the front end needs when running, as installed. */
function npmPackages() {
  if (!existsSync(join(DESKTOP, "node_modules"))) throw new Error("apps/desktop/node_modules is missing: run pnpm install there first");
  const manifestOf = (dir) => JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  const locate = (from, name) => {
    for (let dir = from; ; dir = dirname(dir)) {
      const candidate = join(dir, "node_modules", name);
      if (existsSync(candidate)) return realpathSync(candidate);
      if (dirname(dir) === dir) return null;
    }
  };
  const found = new Map();
  const queue = [realpathSync(DESKTOP)];
  for (const dir of queue) {
    const manifest = manifestOf(dir);
    for (const name of Object.keys({ ...manifest.dependencies, ...manifest.optionalDependencies })) {
      const path = locate(dir, name);
      if (!path) {
        if (manifest.optionalDependencies?.[name]) continue; // for another system
        throw new Error(`${name}, needed by ${manifest.name}, is not installed: run pnpm install`);
      }
      if (found.has(path)) continue;
      const p = manifestOf(path);
      const author = typeof p.author === "string" ? p.author : p.author?.name;
      found.set(path, { from: "npm", name: p.name, version: p.version, licence: p.license, dir: path, authors: author ? [author] : [], url: `https://www.npmjs.com/package/${p.name}/v/${p.version}` });
      queue.push(path);
    }
  }
  return [...found.values()];
}

/** Parts of the program that are in no lock file. */
function otherParts() {
  const rust = /^rustc (\S+)/.exec(execFileSync("rustc", ["--version"], { cwd: ROOT, encoding: "utf8" }))[1];
  return [
    {
      from: "other",
      name: "Rust standard library",
      version: rust,
      licence: "(MIT OR Apache-2.0) AND Unicode-3.0",
      authors: ["The Rust Project Developers"],
      url: `https://github.com/rust-lang/rust/tree/${rust}/library`,
      texts: [withHolders(standardText("MIT"), ["The Rust Project Developers"]), standardText("Apache-2.0"), standardText("Unicode-3.0")],
    },
    {
      // A compiled library inside the crate webview2-com-sys, which does not mention its licence.
      from: "other",
      name: "Microsoft WebView2 SDK (WebView2Loader)",
      version: "",
      licence: "BSD-3-Clause",
      authors: ["Microsoft Corporation"],
      url: "https://www.nuget.org/packages/Microsoft.Web.WebView2",
      texts: [standardText("Microsoft-WebView2-SDK")],
    },
  ];
}

// --- Notices -------------------------------------------------------------------------------------
/** Names only: addresses are not needed for a notice and need not be collected in our file. */
export const withoutEmail = (author) => author.replace(/[<(][^<>()]*(?:@|:\/\/)[^<>()]*[>)]?|\S+@\S+/g, "").trim();
const withHolders = (text, holders) => text.replace("<year> <copyright holders>", holders.join(", "));

/** Licence of one package, its texts, and what is wrong with it (empty when nothing is). */
export function examine(pkg) {
  const known = KNOWN[`${pkg.from} ${pkg.name}`] ?? {};
  const label = `${pkg.name} ${pkg.version} (${pkg.from})`;
  const problems = [];
  let texts = pkg.texts ?? licenceFiles(pkg.dir).map(readText).filter(Boolean);
  let licence = pkg.licence;
  if (!licence && known.licence) {
    if (texts.some((text) => known.proof.test(text))) licence = known.licence;
    else problems.push(`${label}: its licence file changed, check the entry in KNOWN`);
  }
  const verdict = judge(licence);
  if (verdict.problem) problems.push(`${label}: ${verdict.problem}`);
  if (pkg.dir && verdict.use.includes("MPL-2.0") && optsOutOfGpl(pkg.dir)) problems.push(`${label}: a file says "Incompatible With Secondary Licenses"`);

  const authors = pkg.authors.map(withoutEmail).filter(Boolean);
  // Some packages name a licence without including it: show the usual text of the one we use.
  const standard = texts.length === 0;
  if (standard) {
    texts = verdict.use.flatMap((id) => {
      try {
        return [withHolders(standardText(id), authors.length ? authors : [`the authors of ${pkg.name}`])];
      } catch {
        problems.push(`${label}: no licence text in the package and none in tools/licences/texts/${id}.txt`);
        return [];
      }
    });
  }
  // Choosing the GPL means passing on its text, which the package itself may leave out.
  if (verdict.use.includes("GPL-3.0-or-later") && !standard) texts.unshift(standardText("GPL-3.0-or-later"));
  const entry = { from: pkg.from, name: pkg.name, version: pkg.version, licence, authors, url: known.url?.(pkg.version) ?? pkg.url, texts };
  if (verdict.refused.length && verdict.use.length) entry.use = verdict.use.join(" AND ");
  if (standard) entry.standard = true;
  return { entry, problems, commercial: verdict.commercial, use: verdict.use };
}

/** Puts each different text in the file once; texts that differ only in line breaks are the same. */
export function shareTexts(entries) {
  const index = new Map();
  const texts = [];
  const packages = entries.map((entry) => {
    const numbers = entry.texts.map((text) => {
      const key = text.replace(/\s+/g, " ").trim();
      if (!index.has(key)) index.set(key, texts.push(text.trim()) - 1);
      return index.get(key);
    });
    return { ...entry, texts: [...new Set(numbers)] };
  });
  return { packages, texts };
}

function main(args) {
  const check = args.includes("--check");
  const asked = args.filter((a) => a !== "--check");
  const parts = asked.length ? asked : ["workspace", "app", "npm"];
  const unknown = parts.filter((p) => p !== "npm" && !(p in MANIFESTS));
  if (unknown.length || (asked.length && !check)) throw new Error("usage: third-party-notices.mjs [--check [workspace] [app] [npm]]");

  const all = new Map();
  for (const part of parts) for (const pkg of part === "npm" ? npmPackages() : crates(MANIFESTS[part])) all.set(`${pkg.from} ${pkg.name} ${pkg.version}`, pkg);
  if (!check) for (const pkg of otherParts()) all.set(pkg.name, pkg);

  const order = (a, b) => a.name.localeCompare(b.name, "en") || a.version.localeCompare(b.version, "en");
  const results = [...all.values()].sort(order).map(examine);
  const problems = results.flatMap((r) => r.problems);
  if (problems.length) {
    console.error(`Licences that need a person (${problems.length}):\n  ${problems.join("\n  ")}\nThe rule is in tools/licences/rule.mjs.`);
    process.exit(1);
  }
  for (const { entry, use, commercial } of results) {
    if (entry.use) console.log(`  ${entry.name} ${entry.version}: "${entry.licence}", used here under ${entry.use}${use.join() === commercial?.join() ? "" : `; a commercial build would need ${commercial?.join(" AND ") ?? "another package"}`}`);
    else if (!commercial) console.log(`  ${entry.name} ${entry.version}: "${entry.licence}" does not allow a commercial build`);
  }
  const standard = results.filter((r) => r.entry.standard).map((r) => r.entry.name);
  if (standard.length) console.log(`  No licence text in the package, usual text shown: ${standard.join(", ")}`);
  if (check) return console.log(`${results.length} packages (${parts.join(", ")}): every licence fits AGPL-3.0-only.`);

  const json = JSON.stringify(shareTexts(results.map((r) => r.entry)));
  writeFileSync(OUT, `${json}\n`);
  console.log(`${results.length} packages, ${Math.round(json.length / 1024)} KB: ${relative(ROOT, OUT).replaceAll("\\", "/")}`);
}

if (process.argv[1] && basename(process.argv[1]) === "third-party-notices.mjs") main(process.argv.slice(2));
