import { Copy } from "lucide-react";
import { useState } from "react";
import { copyText } from "@/lib/clipboard";
import { plural, useT } from "@/lib/i18n";
import { CardButton } from "./CardButton";

/** Longer code starts folded to this many lines, also while it is being written, so the page stays put. */
export const LINES_SHOWN = 18;

/** Code as written by the model: language, copy, and "show all" when it is long. Shown as text only. */
export function CodeCard({ code, language }: { code: string; language: string | null }) {
  const t = useT();
  return (
    <div className="rr-card rr-code">
      <div className="rr-card-head">
        <span className="rr-card-label">{language ?? t("workspace.code")}</span>
        <span className="rr-card-actions">
          <CardButton icon={Copy} onClick={() => void copyText(code, t("workspace.codeCopied"))}>
            {t("workspace.copy")}
          </CardButton>
        </span>
      </div>
      <CodeText code={code} />
    </div>
  );
}

/** The body of a code card. */
export function CodeText({ code }: { code: string }) {
  const t = useT();
  const [all, setAll] = useState(false);
  const lines = code.split("\n");
  const long = lines.length > LINES_SHOWN;
  return (
    <>
      <pre tabIndex={0} className="selectable" role="region" aria-label={t("rich.code")}>
        <code>{long && !all ? lines.slice(0, LINES_SHOWN).join("\n") : code}</code>
      </pre>
      {long && (
        <div className="rr-card-foot">
          <span className="rr-card-note num">{plural("rich.lines", lines.length)}</span>
          <span className="rr-card-actions">
            <CardButton onClick={() => setAll(!all)} expanded={all}>
              {all ? t("rich.showLess") : t("rich.showAll")}
            </CardButton>
          </span>
        </div>
      )}
    </>
  );
}
