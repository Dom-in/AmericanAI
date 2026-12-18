/** Markdown parsing and rendering. Lazy-loaded through `Markdown.tsx`; do not import directly. */
import { Check, Copy } from "lucide-react";
import { isValidElement, memo, useState, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { copyText } from "@/lib/clipboard";
import { t, useT } from "@/lib/i18n";

/** Flatten rendered children back to their text (for copying code). */
function textOf(node: ReactNode): string {
  if (node == null || typeof node === "boolean") return "";
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textOf).join("");
  if (isValidElement<{ children?: ReactNode }>(node)) return textOf(node.props.children);
  return "";
}

function languageOf(node: ReactNode): string | null {
  if (isValidElement<{ className?: string }>(node)) {
    const match = /language-([\w+#.-]+)/.exec(node.props.className ?? "");
    return match?.[1] ?? null;
  }
  return Array.isArray(node) ? (node.map(languageOf).find(Boolean) ?? null) : null;
}

function CodeBlock({ children }: { children?: ReactNode }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  const code = textOf(children).replace(/\n$/, "");
  const language = languageOf(children);
  return (
    <div className="code-block">
      <div className="code-block-head">
        <span>{language ?? t("workspace.code")}</span>
        <button
          type="button"
          className="code-copy"
          onClick={() => {
            void copyText(code, t("workspace.codeCopied"));
            setCopied(true);
            window.setTimeout(() => setCopied(false), 1600);
          }}
        >
          {copied ? <Check size={12} aria-hidden /> : <Copy size={12} aria-hidden />}
          {copied ? t("workspace.copied") : t("workspace.copy")}
        </button>
      </div>
      <pre>{children}</pre>
    </div>
  );
}

const components: Components = {
  pre: ({ children }) => <CodeBlock>{children}</CodeBlock>,
  // Following a link would navigate the app's own window away. Links are shown, and copied on click.
  a: ({ href, children }) => (
    <button type="button" className="md-link" title={href ? t("workspace.linkTitle", { href }) : undefined} onClick={() => href && void copyText(href, t("workspace.linkCopied"))}>
      {children}
      {/* The target is not only in the tooltip: screen readers hear where the link points. */}
      {href && <span className="sr-only"> {t("workspace.copiesLink", { href })}</span>}
    </button>
  ),
  // Remote images are blocked by the content security policy; show what the model referenced instead.
  img: ({ alt, src }) => <span className="md-image">[{t("workspace.image")}{alt ? `: ${alt}` : ""}{typeof src === "string" && !src.startsWith("data:") ? `, ${src}` : ""}]</span>,
  table: ({ children }) => (
    <div className="md-table">
      <table>{children}</table>
    </div>
  ),
};

/** One Markdown block (GFM). Raw HTML in the text is not interpreted. Memoised: an unchanged block is not parsed again. */
const Block = memo(function Block({ text, fresh }: { text: string; fresh: boolean }) {
  return (
    <div className={fresh ? "md selectable md-in" : "md selectable"}>
      <ReactMarkdown remarkPlugins={[remarkGfm]} components={components}>
        {text}
      </ReactMarkdown>
    </div>
  );
});

/**
 * The heavy half of `Markdown`: parses already-split blocks with react-markdown
 * and GFM. Loaded on demand by `Markdown.tsx`, so the parser stays out of the
 * startup bundle. Import `Markdown` instead of this module.
 */
export default function MarkdownBlocks({ blocks, fresh }: { blocks: readonly string[]; fresh: boolean }) {
  return (
    <div className="md-blocks">
      {blocks.map((block, i) => (
        <Block key={i} text={block} fresh={fresh} />
      ))}
    </div>
  );
}
