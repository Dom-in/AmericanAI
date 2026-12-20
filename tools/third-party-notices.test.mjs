// Run: node --test tools/third-party-notices.test.mjs
import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";
import { judge, parseExpression } from "./licences/rule.mjs";
import { examine, licenceFiles, shareTexts, withoutEmail } from "./third-party-notices.mjs";

const root = mkdtempSync(join(tmpdir(), "notices-"));
after(() => rmSync(root, { recursive: true, force: true }));
let made = 0;
/** A package on disk with the given files. */
function pkg(licence, files, more = {}) {
  const dir = join(root, String(made++));
  mkdirSync(dir);
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(join(dir, name, ".."), { recursive: true });
    writeFileSync(join(dir, name), text);
  }
  return { from: "Rust", name: "sample", version: "1.0.0", licence, dir, authors: [], url: "https://example.com", ...more };
}

test("licences that fit the AGPL pass", () => {
  for (const ok of ["MIT", "MIT/Apache-2.0", "Apache-2.0 / MIT", "(MIT OR Apache-2.0) AND Unicode-3.0", "Apache-2.0 WITH LLVM-exception", "MPL-2.0", "GPL-3.0-or-later", "ISC AND (Apache-2.0 OR ISC)"]) {
    assert.equal(judge(ok).problem, null, ok);
  }
});

test("missing, unknown and incompatible licences fail", () => {
  for (const bad of [undefined, null, "", " ", "EPL-2.0", "GPL-2.0-only", "SSPL-1.0", "BUSL-1.1", "CC-BY-NC-4.0", "UNLICENSED", "SEE LICENSE IN LICENSE.md", "MIT AND GPL-2.0-only", "GPL-3.0", "MIT OR", "(MIT", "MIT Apache-2.0", { type: "MIT" }]) {
    assert.notEqual(judge(bad).problem, null, JSON.stringify(bad));
  }
});

test("AND binds tighter than OR", () => {
  assert.deepEqual(parseExpression("MIT OR ISC AND Zlib"), { op: "OR", items: [{ id: "MIT" }, { op: "AND", items: [{ id: "ISC" }, { id: "Zlib" }] }] });
  assert.equal(judge("MIT OR EPL-2.0 AND GPL-2.0-only").problem, null);
  assert.notEqual(judge("(MIT OR EPL-2.0) AND GPL-2.0-only").problem, null);
});

test("elkjs: the GPL here, the EPL in a commercial build", () => {
  const verdict = judge("EPL-2.0 OR GPL-3.0-or-later");
  assert.deepEqual(verdict, { problem: null, use: ["GPL-3.0-or-later"], refused: ["EPL-2.0"], commercial: ["EPL-2.0"] });
});

test("a package under the GPL alone rules out a commercial build", () => {
  assert.equal(judge("GPL-3.0-or-later").commercial, null);
  assert.deepEqual(judge("GPL-3.0-or-later OR MIT").commercial, ["MIT"]);
});

test("finds licence files, also of code carried from others, and no source files", () => {
  const { dir } = pkg("MIT", { "LICENSE-MIT": "a", "src/license.rs": "b", "third_party/x/COPYING": "c", "LICENSES/ISC.txt": "d", "node_modules/y/LICENSE": "e", "README.md": "f" });
  const found = licenceFiles(dir).map((f) => f.slice(dir.length + 1).replaceAll("\\", "/"));
  assert.deepEqual(found, ["LICENSE-MIT", "LICENSES/ISC.txt", "third_party/x/COPYING"]);
});

test("a package without a text gets the standard one, with its authors and no addresses", () => {
  const { entry, problems } = examine(pkg("MIT OR Apache-2.0", {}, { authors: ["Ada Example <ada@example.com>"] }));
  assert.deepEqual(problems, []);
  assert.equal(entry.standard, true);
  assert.equal(entry.texts.length, 1);
  assert.match(entry.texts[0], /Copyright \(c\) Ada Example\n/);
});

test("a licence we have no text for fails when the package has none either", () => {
  assert.equal(examine(pkg("Zlib", {})).problems.length, 1);
});

test("a package under the GPL gets its text", () => {
  const { entry } = examine(pkg("EPL-2.0 OR GPL-3.0-or-later", { "LICENSE.md": "Eclipse Public License" }));
  assert.equal(entry.use, "GPL-3.0-or-later");
  assert.match(entry.texts[0], /GNU GENERAL PUBLIC LICENSE/);
});

test("MPL code that opts out of the GPL family fails; the licence quoting that sentence does not", () => {
  const sentence = 'This Source Code Form is "Incompatible With Secondary Licenses"';
  assert.deepEqual(examine(pkg("MPL-2.0", { LICENSE: sentence })).problems, []);
  assert.equal(examine(pkg("MPL-2.0", { LICENSE: "MPL", "src/lib.rs": `// ${sentence}` })).problems.length, 1);
});

test("a missing licence is never guessed from the files", () => {
  assert.equal(examine(pkg(null, { LICENSE: "The MIT License (MIT)" })).problems.length, 1);
});

test("the khroma entry holds only while its licence file says MIT", () => {
  const khroma = { from: "npm", name: "khroma" };
  assert.equal(examine(pkg(undefined, { license: "The MIT License (MIT)" }, khroma)).entry.licence, "MIT");
  assert.notEqual(examine(pkg(undefined, { license: "Something else" }, khroma)).problems.length, 0);
});

test("equal texts are stored once", () => {
  const { packages, texts } = shareTexts([{ texts: ["one  text", "two"] }, { texts: ["one\ntext"] }]);
  assert.deepEqual(texts, ["one  text", "two"]);
  assert.deepEqual(packages.map((p) => p.texts), [[0, 1], [0]]);
});

test("author names lose their addresses", () => {
  assert.equal(withoutEmail("Ada <ada@example.com>"), "Ada");
  assert.equal(withoutEmail("Ada <ada@example.com"), "Ada");
  assert.equal(withoutEmail("Ada ada@example.com"), "Ada");
  assert.equal(withoutEmail("Ada (https://example.com)"), "Ada");
  assert.equal(withoutEmail("Ada (Havvy)"), "Ada (Havvy)");
});
