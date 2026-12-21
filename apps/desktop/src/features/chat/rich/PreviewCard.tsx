import { Copy, Maximize2 } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import { Dialog } from "@/components/Dialog";
import { copyText } from "@/lib/clipboard";
import { plural, useT } from "@/lib/i18n";
import { CardButton } from "./CardButton";
import { CodeText } from "./CodeCard";
import { preparePreview, type Preview } from "./preparePreview";
import { PreviewFrame } from "./PreviewFrame";
import { PreviewError, type PreviewKind, type PreviewProblem } from "./previewRules";
import { ViewSwitch, type CardView } from "./ViewSwitch";

const PROBLEM_KEY = { tooLarge: "htmlPreview.tooLarge", empty: "htmlPreview.empty", needsScript: "htmlPreview.needsScript" } as const satisfies Record<PreviewProblem, string>;

/** The tallest a preview gets inside a message (`--rr-frame-limit` in rich.css). */
export const INLINE_LIMIT = 420;
const FIRST_HEIGHT = 200;
/** A frame is made this far before it comes into view. */
const MARGIN = 600;

/** Heights already measured, so a preview that comes back into view does not push the chat around. */
const heights = new Map<string, number>();
function rememberHeight(source: string, height: number) {
  heights.delete(source);
  heights.set(source, height);
  if (heights.size > 200) heights.delete(heights.keys().next().value!);
}

/** Whether the element is on the screen or close to it. Far away the frame is taken down again. */
function useNear(ref: RefObject<Element | null>): boolean {
  const [near, setNear] = useState(false);
  // Known before the first picture on the screen, so the card does not start as something else.
  useLayoutEffect(() => {
    const box = ref.current?.getBoundingClientRect();
    if (box && box.top < window.innerHeight + MARGIN && box.bottom > -MARGIN) setNear(true);
  }, [ref]);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    // The chat scrolls inside the window, which `rootMargin` does not reach; `scrollMargin` does.
    const options: IntersectionObserverInit & { scrollMargin: string } = { rootMargin: `${MARGIN}px`, scrollMargin: `${MARGIN}px` };
    const observer = new IntersectionObserver((entries) => setNear(entries[entries.length - 1]!.isIntersecting), options);
    observer.observe(el);
    return () => observer.disconnect();
  }, [ref]);
  return near;
}

type Prepared = { preview: Preview; problem: null } | { preview: null; problem: PreviewProblem };

function prepare(source: string, kind: PreviewKind, blockedLabel: string): Prepared {
  try {
    return { preview: preparePreview(source, kind, blockedLabel), problem: null };
  } catch (error) {
    return { preview: null, problem: error instanceof PreviewError ? error.problem : "tooLarge" };
  }
}

/**
 * A web page or an SVG picture from a reply, shown as it looks. `open` means its code is still
 * arriving: only the code is shown. `live` means it came while the reply was being written. The page is untrusted; see `PreviewFrame` for what holds it.
 */
export function PreviewCard({ source, kind, open, live = false }: { source: string; kind: PreviewKind; open: boolean; live?: boolean }) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const near = useNear(ref);
  const [view, setView] = useState<CardView>("preview");
  const [height, setHeight] = useState<number | null>(() => heights.get(source) ?? null);
  const [expanded, setExpanded] = useState(false);
  const [clicks, setClicks] = useState(0);
  const blockedLabel = t("htmlPreview.pictureBlocked");
  const wanted = !open && (near || expanded);
  const [prepared, setPrepared] = useState<Prepared | null>(null);
  const fresh = useMemo(() => (wanted ? prepare(source, kind, blockedLabel) : null), [wanted, source, kind, blockedLabel]);
  // Kept while the card is out of view: its buttons and notes stay the same.
  useEffect(() => void (fresh && setPrepared(fresh)), [fresh]);
  const { preview = null, problem = null } = fresh ?? prepared ?? {};

  const name = kind.toUpperCase();
  const title = t("htmlPreview.title", { language: name });
  const showCode = open || problem !== null || view === "code";
  // Just written: the code stays until the picture has its height, then they change places once.
  const waiting = !showCode && live && height === null;
  const shown = Math.min(height ?? FIRST_HEIGHT, INLINE_LIMIT);
  const cut = height !== null && height > INLINE_LIMIT;
  const notes = preview && (
    <>
      {preview.text && <span className="sr-only">{t("htmlPreview.shows", { text: preview.text })}</span>}
      {preview.hadScript && <span>{t("htmlPreview.scriptNotRun")}</span>}
      {preview.blocked > 0 && <span>{plural("htmlPreview.picturesBlocked", preview.blocked)}</span>}
    </>
  );
  return (
    <div ref={ref} className="rr-card rr-code rr-preview" data-preview={kind}>
      <div className="rr-card-head">
        <span className="rr-card-label">{name}</span>
        <span className="rr-card-actions">
          {!open && problem === null && <ViewSwitch view={view} onChange={setView} label={t("htmlPreview.view")} />}
          <CardButton icon={Copy} onClick={() => void copyText(source, t("workspace.codeCopied"))}>
            {t("workspace.copy")}
          </CardButton>
          {!open && problem === null && (
            <CardButton icon={Maximize2} onClick={() => setExpanded(true)}>
              {t("rich.expand")}
            </CardButton>
          )}
        </span>
      </div>
      {problem !== null && (
        <p className="rr-diagram-note" role="note">
          {t(PROBLEM_KEY[problem])}
        </p>
      )}
      {(showCode || waiting) && <CodeText code={source} />}
      {!showCode && (
        <div className={waiting ? "rr-preview-body rr-preview-waiting" : "rr-preview-body"} aria-hidden={waiting || undefined}>
          {/* Clicks never reach the page. A click here points to the line that says so. */}
          <div className="rr-preview-view" style={{ height: shown }} data-cut={cut || undefined} onClick={() => setClicks((n) => n + 1)}>
            {near && preview && (
              <PreviewFrame
                html={preview.html}
                title={title}
                onHeight={(h) => {
                  rememberHeight(source, h);
                  setHeight(h);
                }}
              />
            )}
          </div>
          <div className="rr-card-foot rr-preview-foot">
            <span key={clicks} className={clicks > 0 ? "rr-preview-made rr-preview-poked" : "rr-preview-made"}>
              {t("htmlPreview.made")}
            </span>
            {notes}
          </div>
        </div>
      )}
      {expanded && preview && (
        <Dialog open onClose={() => setExpanded(false)} title={title} description={t("htmlPreview.made")} size="lg">
          <div className="rr-preview-full" tabIndex={0} role="region" aria-label={title} data-autofocus>
            <PreviewFrame html={preview.html} title={title} />
          </div>
          <p className="rr-preview-notes">{notes}</p>
        </Dialog>
      )}
    </div>
  );
}
