/** What was handed in for a task. The words of an outside AI app are marked as its own, never as AmericanAI's. */
import type { ReactNode } from "react";
import { useT } from "@/lib/i18n";
import { outsideResult } from "@/lib/outsideResult";
import { Disclosure } from "./Disclosure";

/** `around` wraps the words themselves, given their lines (to comment on them). */
export function ResultText({ text, around = (words) => words }: { text: string; around?: (words: ReactNode, lines: string[]) => ReactNode }) {
  const t = useT();
  const outside = outsideResult(text);
  if (!outside) return around(<p className="prose selectable">{text}</p>, text.split("\n"));
  const { words, record } = outside;
  return (
    <div className="stack">
      <p className="muted">{t(words ? "reviews.outsideSays" : "reviews.outsideSaidNothing")}</p>
      {words && around(<div className="md"><blockquote className="prose selectable">{words}</blockquote></div>, words.split("\n"))}
      <Disclosure inline title={t("records.details")}>
        <p className="prose muted selectable">{record}</p>
      </Disclosure>
    </div>
  );
}
