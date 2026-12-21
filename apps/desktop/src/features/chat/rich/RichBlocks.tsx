/** Parsing and rendering. Lazy-loaded through `RichReply.tsx`; do not import directly. */
import { Check } from "lucide-react";
import { createContext, memo, useContext, useState } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { copyText } from "@/lib/clipboard";
import { t, useT } from "@/lib/i18n";
import { insideFence } from "@/lib/stream";
import { CodeCard } from "./CodeCard";
import { DiagramCard } from "./DiagramCard";
import { isDiagramLanguage } from "./diagramRules";
import { PreviewCard } from "./PreviewCard";
import { previewKind } from "./previewRules";
import { MAX_BLOCK_CHARS } from "./split";
import { tableComponents } from "./TableCard";
import { treeText, type TreeNode } from "./table";

function languageOf(code: { properties?: Record<string, unknown> } | undefined): string | null {
  const names = code?.properties?.className;
  const found = Array.isArray(names) ? names.find((n) => typeof n === "string" && n.startsWith("language-")) : undefined;
  return typeof found === "string" ? found.slice("language-".length, "language-".length + 24) || null : null;
}

/** Whether the code being shown is still arriving: a half-written diagram or page is not drawn. */
const OpenFence = createContext(false);
/** Whether the block first appeared while the reply was being written. */
const Arrived = createContext(false);

function Fenced({ code, language }: { code: string; language: string | null }) {
  const open = useContext(OpenFence);
  const arrived = useContext(Arrived);
  if (isDiagramLanguage(language)) return <DiagramCard source={code} open={open} />;
  const kind = previewKind(language);
  return kind ? <PreviewCard source={code} kind={kind} open={open} live={arrived} /> : <CodeCard code={code} language={language} />;
}

/** A checklist mark. It shows what the model wrote and is not a control. */
function TaskMark({ done }: { done: boolean }) {
  const t = useT();
  return (
    <span className={done ? "rr-task rr-task-done" : "rr-task"}>
      {done && <Check size={11} strokeWidth={3} aria-hidden />}
      <span className="sr-only">{done ? t("rich.done") : t("rich.notDone")}</span>
    </span>
  );
}

const components: Components = {
  ...tableComponents,
  // The page already has its h1 and h2; a reply's headings sit below them in the outline.
  h1: ({ children }) => <h3 className="rr-h1">{children}</h3>,
  h2: ({ children }) => <h4 className="rr-h2">{children}</h4>,
  h3: ({ children }) => <h5 className="rr-h3">{children}</h5>,
  h4: ({ children }) => <h6 className="rr-h3">{children}</h6>,
  h5: ({ children }) => <h6 className="rr-h3">{children}</h6>,
  h6: ({ children }) => <h6 className="rr-h3">{children}</h6>,
  pre: ({ node }) => {
    const code = node?.children.find((c) => c.type === "element" && c.tagName === "code");
    return <Fenced code={code ? treeText(code as TreeNode).replace(/\n$/, "") : ""} language={code?.type === "element" ? languageOf(code) : null} />;
  },
  input: ({ checked }) => <TaskMark done={checked === true} />,
  // Following a link would navigate the app's own window away. Links are shown, and copied on click.
  // An unsafe address (javascript:, data:) arrives here empty: its text stays, as plain text.
  a: ({ href, children }) =>
    href ? (
      <button type="button" className="rr-link" title={t("workspace.linkTitle", { href })} onClick={() => void copyText(href, t("workspace.linkCopied"))}>
        {children}
        <span className="sr-only"> {t("workspace.copiesLink", { href })}</span>
      </button>
    ) : (
      <span>{children}</span>
    ),
  // Nothing is fetched for a reply; show what the model referenced instead.
  img: ({ alt, src }) => <span className="rr-image">[{t("workspace.image")}{alt ? `: ${alt}` : ""}{typeof src === "string" && src ? `, ${src}` : ""}]</span>,
};

/**
 * One block. Memoised on its text: a finished block is not parsed again while the reply grows or
 * when it ends. Whether it fades in is decided once, when it first appears.
 */
const Block = memo(
  function Block({ text, fresh, open }: { text: string; fresh: boolean; open: boolean }) {
    const [arrived] = useState(fresh);
    const className = arrived ? "rr selectable rr-in" : "rr selectable";
    if (text.length > MAX_BLOCK_CHARS) {
      return (
        <div className={className}>
          <CodeCard code={text} language={t("rich.plainText")} />
        </div>
      );
    }
    return (
      <div className={className}>
        <Arrived value={arrived}>
          <OpenFence value={open}>
            <ReactMarkdown remarkPlugins={[remarkGfm]} components={components}>
              {text}
            </ReactMarkdown>
          </OpenFence>
        </Arrived>
      </div>
    );
  },
  (a, b) => a.text === b.text && a.open === b.open,
);

export default function RichBlocks({ blocks, fresh }: { blocks: readonly string[]; fresh: boolean }) {
  return (
    <div className="rr-blocks">
      {blocks.map((block, i) => (
        <Block key={i} text={block} fresh={fresh} open={fresh && i === blocks.length - 1 && insideFence(block)} />
      ))}
    </div>
  );
}
