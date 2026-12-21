/** Three first messages for an empty chat. Choosing one only puts it in the message box. */
import { PencilLine } from "lucide-react";
import { useT } from "@/lib/i18n";
import "@/features/first-run/first-run.css";
import { FIRST_MESSAGES, firstMessageSet } from "./openers";

export function FirstMessages({ title, onChoose }: { title: string; onChoose: (text: string) => void }) {
  const t = useT();
  const set = firstMessageSet(title);
  return (
    <section className="first-messages" aria-label={t("firstMessages.label")}>
      <ul className="start-jobs">
        {FIRST_MESSAGES.map((n) => {
          const text = t(`firstMessages.${set}.${n}`);
          return (
            <li key={n}>
              <button type="button" className="start-job" onClick={() => onChoose(text)}>
                <PencilLine size={16} aria-hidden />
                {text}
              </button>
            </li>
          );
        })}
      </ul>
      <p className="start-note">{t("firstMessages.note")}</p>
    </section>
  );
}
