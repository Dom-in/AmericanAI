import { lazy, Suspense, useMemo } from "react";
import { liveText, splitReply } from "./split";
import "./rich.css";

let pending: Promise<typeof import("./RichBlocks")> | null = null;
/** Start loading the parser (react-markdown + GFM). Safe to call more than once; a failed load can be retried. */
export function preloadRichReply() {
  pending ??= import("./RichBlocks").catch((error: unknown) => {
    pending = null;
    throw error;
  });
  return pending;
}

const RichBlocks = lazy(preloadRichReply);

// Not on the startup path, but fetched once the app is idle so the first chat rarely shows the fallback.
if (typeof window !== "undefined") {
  const idle = window.requestIdleCallback ?? ((cb: () => void) => window.setTimeout(cb, 1500));
  // A failure here is not final: rendering a reply loads it again and reports the error.
  idle(() => void preloadRichReply().catch(() => undefined));
}

/** The same blocks as plain text in the same containers, shown while the parser loads. */
function PlainBlocks({ blocks }: { blocks: readonly string[] }) {
  return (
    <div className="rr-blocks">
      {blocks.map((block, i) => (
        <div key={i} className="rr selectable">
          <p className="rr-plain">{block}</p>
        </div>
      ))}
    </div>
  );
}

/**
 * A model's reply: headings, lists, checklists, tables and code as calm cards. Pass `streaming`
 * while it is still arriving: finished blocks are left alone and only the last one is redrawn.
 * The text is untrusted: HTML in it is never interpreted, links only copy, nothing is fetched.
 */
export function RichReply({ text, streaming = false }: { text: string; streaming?: boolean }) {
  const blocks = useMemo(() => splitReply(streaming ? liveText(text) : text), [text, streaming]);
  return (
    <Suspense fallback={<PlainBlocks blocks={blocks} />}>
      <RichBlocks blocks={blocks} fresh={streaming} />
    </Suspense>
  );
}
