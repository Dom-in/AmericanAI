import { lazy, Suspense, useMemo } from "react";
import { holdBackUnfinished, splitBlocks } from "@/lib/stream";

/** Start loading the Markdown parser (react-markdown + GFM). Safe to call more than once. */
let pending: Promise<typeof import("./MarkdownRenderer")> | null = null;
export function preloadMarkdown() {
  pending ??= import("./MarkdownRenderer");
  return pending;
}

const MarkdownBlocks = lazy(preloadMarkdown);

// The parser is not on the startup path, but fetch it once the app is idle so the
// first conversation opened rarely shows the plain-text fallback.
if (typeof window !== "undefined") {
  const idle = window.requestIdleCallback ?? ((cb: () => void) => window.setTimeout(cb, 1500));
  idle(() => void preloadMarkdown());
}

/**
 * Shown while the parser loads: the same blocks as plain text in the same
 * containers, so spacing and wrapping barely move when the rendered version
 * replaces it.
 */
export function PlainBlocks({ blocks }: { blocks: readonly string[] }) {
  return (
    <div className="md-blocks">
      {blocks.map((block, i) => (
        <div key={i} className="md selectable">
          <p style={{ whiteSpace: "pre-wrap" }}>{block}</p>
        </div>
      ))}
    </div>
  );
}

/**
 * Model output rendered block by block. While `streaming`, finished blocks keep
 * their identity so only the growing last block is re-parsed, blocks that
 * arrive fade in, and half-typed syntax at the very end is held back.
 *
 * The parser loads on demand; until then the text shows as plain blocks.
 */
export function Markdown({ text, streaming = false }: { text: string; streaming?: boolean }) {
  const blocks = useMemo(() => splitBlocks(streaming ? holdBackUnfinished(text) : text), [text, streaming]);
  return (
    <Suspense fallback={<PlainBlocks blocks={blocks} />}>
      <MarkdownBlocks blocks={blocks} fresh={streaming} />
    </Suspense>
  );
}
