// Which licences may be inside AmericanAI's AGPL-3.0-only build. No file access here: see
// third-party-notices.mjs for the part that reads packages.
//
// The rule is a list of licences known to be compatible. Anything else fails, also a licence that
// may well be fine: a person reads it and adds it here, the script never guesses.

/** Compatible with AGPL-3.0-only, in the order we choose when a package offers several. */
const COMPATIBLE = [
  "MIT",
  "MIT-0",
  "0BSD",
  "ISC",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "Zlib",
  "BSL-1.0",
  "Unlicense",
  "CC0-1.0",
  "Unicode-3.0",
  "Unicode-DFS-2016",
  "Apache-2.0",
  "Apache-2.0 WITH LLVM-exception",
  // Through MPL section 3.3, unless a file says "Incompatible With Secondary Licenses"; the
  // collecting script looks for that notice.
  "MPL-2.0",
  "LGPL-2.1-or-later",
  "LGPL-3.0-only",
  "LGPL-3.0-or-later",
  "GPL-2.0-or-later",
  // Through section 13 of the GPL and the AGPL.
  "GPL-3.0-only",
  "GPL-3.0-or-later",
  "AGPL-3.0-only",
  "AGPL-3.0-or-later",
];

/** Licences that would rule out a closed product under our commercial licence. */
const STRONG_COPYLEFT = /^A?GPL-/;
/** Not compatible with the AGPL, but usable in a commercial build: it binds its own files only. */
const COMMERCIAL_ONLY = ["EPL-2.0"];

/**
 * Parses a licence expression (SPDX, plus the old "MIT/Apache-2.0").
 * Returns { id } or { op: "AND" | "OR", items }. Throws when it cannot be read.
 */
export function parseExpression(text) {
  const tokens = text.replaceAll("/", " OR ").match(/[()]|[^\s()]+/g) ?? [];
  let at = 0;
  const fail = () => {
    throw new Error(`cannot read the licence expression "${text}"`);
  };
  const term = () => {
    const token = tokens[at++];
    if (token === "(") {
      const inner = either();
      if (tokens[at++] !== ")") fail();
      return inner;
    }
    if (token === undefined || /^(?:AND|OR|WITH|\))$/.test(token)) fail();
    if (tokens[at] !== "WITH") return { id: token };
    const exception = tokens[at + 1];
    if (exception === undefined || /^(?:AND|OR|WITH|[()])$/.test(exception)) fail();
    at += 2;
    return { id: `${token} WITH ${exception}` };
  };
  const list = (op, next) => {
    const items = [next()];
    while (tokens[at] === op) {
      at++;
      items.push(next());
    }
    return items.length === 1 ? items[0] : { op, items };
  };
  const both = () => list("AND", term);
  const either = () => list("OR", both);
  const tree = either();
  if (at !== tokens.length) fail();
  return tree;
}

/** The licences to use from `allowed` (best first) so that the whole expression is met, or null. */
function choose(node, allowed) {
  if (node.id !== undefined) return allowed.includes(node.id) ? [node.id] : null;
  const options = node.items.map((item) => choose(item, allowed));
  if (node.op === "AND") return options.includes(null) ? null : [...new Set(options.flat())];
  const worst = (ids) => Math.max(...ids.map((id) => allowed.indexOf(id)));
  return options.filter((o) => o !== null).sort((a, b) => worst(a) - worst(b))[0] ?? null;
}

const idsOf = (node) => (node.id !== undefined ? [node.id] : node.items.flatMap(idsOf));

/**
 * Judges one licence expression.
 * - `problem`: why the package may not ship, or null.
 * - `use`: the licences we use it under.
 * - `refused`: licences it also offers that do not fit the AGPL, so the choice matters.
 * - `commercial`: the licences a commercial build would use, or null when there is none.
 */
export function judge(expression) {
  if (typeof expression !== "string" || !expression.trim()) return { problem: "no licence is given", use: [], refused: [], commercial: null };
  let tree;
  try {
    tree = parseExpression(expression);
  } catch (error) {
    return { problem: error.message, use: [], refused: [], commercial: null };
  }
  const use = choose(tree, COMPATIBLE);
  const commercial = choose(tree, [...COMPATIBLE.filter((id) => !STRONG_COPYLEFT.test(id)), ...COMMERCIAL_ONLY]);
  const refused = [...new Set(idsOf(tree))].filter((id) => !COMPATIBLE.includes(id));
  if (!use) return { problem: `"${expression}" is not on the list of licences that fit AGPL-3.0-only`, use: [], refused, commercial };
  return { problem: null, use, refused, commercial };
}
