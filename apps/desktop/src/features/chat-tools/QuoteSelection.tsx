/**
 * A "Quote" button next to selected text in a conversation. Put it beside the message list; it
 * looks for text selected inside one element with `data-message-id` in `container`. Selections
 * that cross two messages are ignored. Keyboard users have "Quote" on each message (MessageTools).
 */
import { Quote } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { tooltipPosition } from "@/components/Tooltip";
import { Button, cx } from "@/components/ui";
import type { ChatQuote } from "@/lib/api-chat-tools";
import { useT } from "@/lib/i18n";
import { quoteText } from "./quote";
import "./chat-tools.css";

interface Passage {
  quote: ChatQuote;
  rect: DOMRect;
}

const messageAround = (node: Node | null): HTMLElement | null => (node instanceof Element ? node : node?.parentElement)?.closest<HTMLElement>("[data-message-id]") ?? null;

function selectedPassage(container: HTMLElement | null): Passage | null {
  const selection = document.getSelection();
  if (!container || !selection || selection.isCollapsed || selection.rangeCount === 0) return null;
  const message = messageAround(selection.anchorNode);
  const id = message?.dataset.messageId;
  if (!id || !container.contains(message) || messageAround(selection.focusNode) !== message) return null;
  const text = quoteText(selection.toString());
  const rect = selection.getRangeAt(0).getBoundingClientRect();
  const view = container.getBoundingClientRect();
  if (!text || rect.bottom < view.top || rect.top > view.bottom) return null;
  return { quote: { message_id: id, text }, rect };
}

export function QuoteSelection({ container, onQuote }: { container: RefObject<HTMLElement | null>; onQuote: (quote: ChatQuote) => void }) {
  const t = useT();
  const [passage, setPassage] = useState<Passage | null>(null);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);
  const tip = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let dragging = false;
    const read = () => setPassage(dragging ? null : selectedPassage(container.current));
    const down = (e: PointerEvent) => {
      dragging = !tip.current?.contains(e.target as Node);
    };
    const up = () => {
      dragging = false;
      // The browser drops an old selection only after the click.
      window.setTimeout(read);
    };
    const key = (e: KeyboardEvent) => e.key === "Escape" && setPassage(null);
    document.addEventListener("selectionchange", read);
    document.addEventListener("pointerdown", down);
    document.addEventListener("pointerup", up);
    document.addEventListener("pointercancel", up);
    document.addEventListener("keydown", key);
    window.addEventListener("scroll", read, true);
    window.addEventListener("resize", read);
    return () => {
      document.removeEventListener("selectionchange", read);
      document.removeEventListener("pointerdown", down);
      document.removeEventListener("pointerup", up);
      document.removeEventListener("pointercancel", up);
      document.removeEventListener("keydown", key);
      window.removeEventListener("scroll", read, true);
      window.removeEventListener("resize", read);
    };
  }, [container]);

  useLayoutEffect(() => {
    const size = tip.current?.getBoundingClientRect();
    setPos(passage && size ? tooltipPosition(passage.rect, size, "top", { width: window.innerWidth, height: window.innerHeight }) : null);
  }, [passage]);

  if (!passage) return null;
  return (
    <div ref={tip} className={cx("quote-tip", pos && "is-placed")} style={pos ?? undefined}>
      <Button
        size="sm"
        icon={Quote}
        // Pressing must not clear the selection being quoted.
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => {
          onQuote(passage.quote);
          document.getSelection()?.removeAllRanges();
          setPassage(null);
        }}
      >
        {t("chatTools.quote")}
      </Button>
    </div>
  );
}
