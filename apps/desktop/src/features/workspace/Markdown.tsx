import { Check, Copy } from "lucide-react";
import { isValidElement, memo, useMemo, useState, type ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { copyText } from "@/lib/clipboard";
import { holdBackUnfinished, splitBlocks } from "@/lib/stream";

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
  const [copied, setCopied] = useState(false);
  const code = textOf(children).replace(/\n$/, "");
  const language = languageOf(children);
  return (
    <div className="code-block">
      <div className="code-block-head">
        <span>{language ?? "code"}</span>
        <button
          type="button"
          className="code-copy"
          onClick={() => {
            void copyText(code, "Code copied");
            setCopied(true);
            window.setTimeout(() => setCopied(false), 1600);
          }}
        >
          {copied ? <Check size={12} aria-hidden /> : <Copy size={12} aria-hidden />}
          {copied ? "Copied" : "Copy"}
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
    <button type="button" className="md-link" title={href ? `${href} (click to copy)` : undefined} onClick={() => href && void copyText(href, "Link copied")}>
      {children}
    </button>
  ),
  // Remote images are blocked by the content security policy; show what the model referenced instead.
  img: ({ alt, src }) => <span className="md-image">[image{alt ? `: ${alt}` : ""}{typeof src === "string" && !src.startsWith("data:") ? `, ${src}` : ""}]</span>,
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
 * Model output rendered block by block. While `streaming`, finished blocks keep
 * their identity so only the growing last block is re-parsed, blocks that
 * arrive fade in, and half-typed syntax at the very end is held back.
 */
export function Markdown({ text, streaming = false }: { text: string; streaming?: boolean }) {
  const blocks = useMemo(() => splitBlocks(streaming ? holdBackUnfinished(text) : text), [text, streaming]);
  return (
    <div className="md-blocks">
      {blocks.map((block, i) => (
        <Block key={i} text={block} fresh={streaming} />
      ))}
    </div>
  );
}
