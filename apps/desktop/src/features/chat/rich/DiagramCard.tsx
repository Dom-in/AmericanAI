import { Copy, Maximize2 } from "lucide-react";
import { useEffect, useRef, useState, useSyncExternalStore, type RefObject } from "react";
import { Dialog } from "@/components/Dialog";
import { copyText } from "@/lib/clipboard";
import { useT } from "@/lib/i18n";
import { CardButton } from "./CardButton";
import { CodeText } from "./CodeCard";
import { DiagramError, type DiagramProblem } from "./diagramRules";
import { knownDrawing, renderDiagram, themeKey, type Drawing } from "./renderDiagram";

const PROBLEM_KEY = { tooLarge: "rich.diagramTooLarge", blocked: "rich.diagramBlocked", syntax: "rich.diagramSyntax", timeout: "rich.diagramTimeout" } as const satisfies Record<DiagramProblem, string>;

function watchTheme(changed: () => void) {
  const observer = new MutationObserver(changed);
  observer.observe(document.documentElement, { attributeFilter: ["data-theme", "data-accent", "data-contrast"] });
  return () => observer.disconnect();
}

/** True once the element has come near the screen. */
function useSeen(ref: RefObject<Element | null>, already: boolean): boolean {
  const [seen, setSeen] = useState(already);
  useEffect(() => {
    const el = ref.current;
    if (seen || !el) return;
    const observer = new IntersectionObserver((entries) => entries.some((e) => e.isIntersecting) && setSeen(true), { rootMargin: "200px" });
    observer.observe(el);
    return () => observer.disconnect();
  }, [ref, seen]);
  return seen;
}

/**
 * A Mermaid diagram with Preview / Code, Copy and Expand. `open` means its code is still arriving:
 * the code is shown and nothing is drawn yet. When drawing fails the code stays, with the reason.
 */
export function DiagramCard({ source, open }: { source: string; open: boolean }) {
  const t = useT();
  const ref = useRef<HTMLDivElement>(null);
  const theme = useSyncExternalStore(watchTheme, themeKey, () => "");
  const [view, setView] = useState<"preview" | "code">("preview");
  const [drawing, setDrawing] = useState<Drawing | undefined>(() => (open || typeof document === "undefined" ? undefined : knownDrawing(source)));
  const [problem, setProblem] = useState<DiagramProblem | null>(null);
  const [writtenHere] = useState(open);
  const [expanded, setExpanded] = useState(false);
  const seen = useSeen(ref, drawing !== undefined);

  useEffect(() => {
    if (open || !seen) return;
    let current = true;
    setProblem(null);
    // While a new theme is drawn the previous picture stays, so the card never blinks.
    renderDiagram(source).then(
      (next) => current && setDrawing(next),
      (error: unknown) => {
        if (!current) return;
        setDrawing(undefined);
        setProblem(error instanceof DiagramError ? error.problem : "syntax");
      },
    );
    return () => {
      current = false;
    };
  }, [source, open, seen, theme]);

  // A diagram that was just written goes straight from its code to the picture, without an empty step.
  const showCode = open || problem !== null || view === "code" || (writtenHere && !drawing);
  const picture = drawing && <img className="rr-diagram-img" src={drawing.src} width={drawing.width} height={drawing.height} alt={t("rich.diagramAlt")} draggable={false} />;
  return (
    <div ref={ref} className="rr-card rr-code rr-diagram">
      <div className="rr-card-head">
        <span className="rr-card-label">{t("rich.diagram")}</span>
        <span className="rr-card-actions">
          {!open && problem === null && (
            <span className="rr-switch" role="group" aria-label={t("rich.view")}>
              {(["preview", "code"] as const).map((v) => (
                <button key={v} type="button" className="rr-card-btn" aria-pressed={view === v} onClick={() => setView(v)}>
                  {t(v === "preview" ? "rich.preview" : "rich.code")}
                </button>
              ))}
            </span>
          )}
          <CardButton icon={Copy} onClick={() => void copyText(source, t("rich.diagramCopied"))}>
            {t("workspace.copy")}
          </CardButton>
          {drawing && (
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
      {showCode ? <CodeText code={source} /> : <div className="rr-diagram-view">{picture ?? <span className="rr-card-note">{t("rich.drawing")}</span>}</div>}
      {expanded && drawing && (
        <Dialog open onClose={() => setExpanded(false)} title={t("rich.diagram")} size="lg">
          <div className="rr-diagram-full" tabIndex={0} role="region" aria-label={t("rich.diagram")}>
            {picture}
          </div>
        </Dialog>
      )}
    </div>
  );
}
