import { Copy, FileSpreadsheet } from "lucide-react";
import { Children, cloneElement, createContext, isValidElement, useContext, useMemo, useState, type ReactElement, type ReactNode } from "react";
import type { Components } from "react-markdown";
import { copyText } from "@/lib/clipboard";
import { plural, useT } from "@/lib/i18n";
import { CardButton } from "./CardButton";
import { tableRows, toCsv, toMarkdown, type TreeNode } from "./table";

/** Rows shown before "Show all": a long table must not bury the rest of the reply. */
export const ROWS_SHOWN = 50;

const TableContext = createContext<{ labels: readonly string[]; limit: number }>({ labels: [], limit: ROWS_SHOWN });

/** A table as a card: header band, hairline rows, and a quiet footer with the copy actions. */
export function TableCard({ node, children }: { node?: TreeNode; children?: ReactNode }) {
  const t = useT();
  const [all, setAll] = useState(false);
  const rows = useMemo(() => (node ? tableRows(node) : []), [node]);
  const labels = rows[0] ?? [];
  const count = Math.max(0, rows.length - 1);
  const context = useMemo(() => ({ labels, limit: all ? Infinity : ROWS_SHOWN }), [labels, all]);
  return (
    <div className="rr-card rr-table" data-columns={labels.length > 2 ? "many" : "few"}>
      {/* Wide tables scroll inside the card, so the scroller takes the keyboard too. */}
      <div className="rr-table-scroll" tabIndex={0} role="region" aria-label={t("rich.table")}>
        <TableContext value={context}>
          {/* Roles are spelled out: on narrow cards the rows become blocks, which would drop them. */}
          <table role="table">{children}</table>
        </TableContext>
      </div>
      <div className="rr-card-foot">
        <span className="rr-card-note num">{plural("rich.rows", count)}</span>
        {count > ROWS_SHOWN && (
          <CardButton onClick={() => setAll(!all)} expanded={all}>
            {all ? t("rich.showLess") : t("rich.showAll")}
          </CardButton>
        )}
        <span className="rr-card-actions">
          <CardButton icon={Copy} onClick={() => void copyText(toMarkdown(rows), t("rich.tableCopied"))}>
            {t("workspace.copy")}
          </CardButton>
          <CardButton icon={FileSpreadsheet} onClick={() => void copyText(toCsv(rows), t("rich.csvCopied"))}>
            {t("rich.copyCsv")}
          </CardButton>
        </span>
      </div>
    </div>
  );
}

function Body({ children }: { children?: ReactNode }) {
  const { limit } = useContext(TableContext);
  const rows = Children.toArray(children).filter((row) => isValidElement(row));
  return <tbody role="rowgroup">{rows.length > limit ? rows.slice(0, limit) : rows}</tbody>;
}

/** Gives each cell its column name, which narrow cards show in front of the value. */
function Row({ children }: { children?: ReactNode }) {
  const { labels } = useContext(TableContext);
  return (
    <tr role="row">
      {Children.toArray(children)
        .filter((cell): cell is ReactElement<Record<string, unknown>> => isValidElement(cell))
        .map((cell, i) => cloneElement(cell, { "data-label": labels[i] ?? "" }))}
    </tr>
  );
}

type CellProps = { children?: ReactNode; style?: React.CSSProperties; "data-label"?: string };

const YES = /^[✓✔✅]\uFE0F?$/u;
const NO = /^[✗✘❌]\uFE0F?$/u;

function Cell({ children, style, "data-label": label }: CellProps) {
  const text = typeof children === "string" ? children.trim() : "";
  const mark = YES.test(text) ? "rr-yes" : NO.test(text) ? "rr-no" : undefined;
  return (
    <td role="cell" style={style} data-label={label}>
      {mark ? <span className={mark}>{children}</span> : children}
    </td>
  );
}

export const tableComponents: Components = {
  table: ({ node, children }) => <TableCard node={node as TreeNode | undefined}>{children}</TableCard>,
  thead: ({ children }) => <thead role="rowgroup">{children}</thead>,
  tbody: ({ children }) => <Body>{children}</Body>,
  tr: ({ children }) => <Row>{children}</Row>,
  th: ({ children, style }) => (
    <th role="columnheader" scope="col" style={style}>
      {children}
    </th>
  ),
  td: ({ node: _node, ...props }) => <Cell {...(props as CellProps)} />,
};
