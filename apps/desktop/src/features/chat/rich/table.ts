/** Table text for the clipboard. Pure. */

export type Rows = readonly (readonly string[])[];

/**
 * What a spreadsheet may run as a formula: = + - @ at the start, also behind spaces, control
 * characters or invisible marks, and in their full-width forms.
 */
const FORMULA_START = /^[\s\p{Cc}\p{Cf}]*[=+\-@\uFF1D\uFF0B\uFF0D\uFF20\u2212]/u;

/** Neutralises a cell that a spreadsheet would treat as a formula, by making it text. */
export function guardFormula(cell: string): string {
  return FORMULA_START.test(cell) ? `'${cell}` : cell;
}

/**
 * CSV (RFC 4180, CRLF) that is safe to open in a spreadsheet. Every cell is quoted: list separators
 * differ by region (Excel splits on ";" in Polish), and an unquoted one could start a new, unguarded cell.
 */
export function toCsv(rows: Rows): string {
  return rows.map((row) => row.map((cell) => `"${guardFormula(cell).replaceAll('"', '""')}"`).join(",")).join("\r\n");
}

/** A Markdown table. Every line starts with "|", so no line is a formula either. */
export function toMarkdown(rows: Rows): string {
  const line = (row: readonly string[]) => `| ${row.map((c) => c.replaceAll("\\", "\\\\").replaceAll("|", "\\|").replace(/\s*\n\s*/g, " ")).join(" | ")} |`;
  const [head, ...body] = rows;
  if (!head) return "";
  return [line(head), `| ${head.map(() => "---").join(" | ")} |`, ...body.map(line)].join("\n");
}

/** The parts of a parsed HTML tree this file reads. */
export interface TreeNode {
  type: string;
  tagName?: string;
  value?: string;
  children?: TreeNode[];
}

export function treeText(node: TreeNode): string {
  if (node.type === "text") return node.value ?? "";
  if (node.tagName === "br") return "\n";
  return (node.children ?? []).map(treeText).join("");
}

/** The cell texts of a parsed table, header row first. */
export function tableRows(table: TreeNode): string[][] {
  const rows: string[][] = [];
  const visit = (node: TreeNode) => {
    if (node.tagName === "tr") rows.push((node.children ?? []).filter((c) => c.tagName === "th" || c.tagName === "td").map((c) => treeText(c).trim()));
    else node.children?.forEach(visit);
  };
  visit(table);
  return rows;
}
