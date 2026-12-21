import { useEffect, useRef } from "react";

/** Wait this long after loading for the frame to take its content's height. */
const SETTLE_MS = 300;

/**
 * The only place where a page from a reply is shown. The empty `sandbox` takes away scripts, forms,
 * new windows, navigation of the app, downloads and any shared origin; `inert` keeps clicks, focus
 * and keys out; the document carries its own policy without network (previewRules.ts). Do not add
 * a sandbox permission here: with scripts and an origin the app's own commands would be in reach.
 *
 * Its height comes from `frame-sizing` in rich.css: the browser reports it, so nothing has to run
 * inside or be read from outside.
 */
export function PreviewFrame({ html, title, onHeight }: { html: string; title: string; onHeight?: (height: number) => void }) {
  const ref = useRef<HTMLIFrameElement>(null);
  const report = useRef(onHeight);
  report.current = onHeight;

  useEffect(() => {
    const frame = ref.current;
    if (!frame) return;
    const empty = frame.offsetHeight;
    let settled = false;
    let timer = 0;
    // The empty frame has a height too; it counts only once the page had time to say another one.
    const tell = () => (settled || frame.offsetHeight !== empty) && frame.offsetHeight > 0 && report.current?.(frame.offsetHeight);
    const onLoad = () => {
      timer = window.setTimeout(() => {
        settled = true;
        tell();
      }, SETTLE_MS);
    };
    frame.addEventListener("load", onLoad);
    const observer = new ResizeObserver(tell);
    observer.observe(frame);
    return () => {
      window.clearTimeout(timer);
      frame.removeEventListener("load", onLoad);
      observer.disconnect();
    };
  }, [html]);

  return <iframe ref={ref} className="rr-frame" sandbox="" referrerPolicy="no-referrer" scrolling="no" tabIndex={-1} inert title={title} srcDoc={html} />;
}
