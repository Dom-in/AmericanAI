import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button } from "@/components/ui";
import type { LearnedItem, ShareTarget } from "@/lib/api-learned";
import { t } from "@/lib/i18n";
import { lessonText } from "@/lib/learned";
import { useDecide } from "./useLearned";

function why(p: ShareTarget): string {
  if (p.same_role && p.same_project) return t("learned.sameBoth");
  return p.same_role ? t("learned.sameRole") : t("learned.sameProject");
}

/** Who else gets a lesson. Nobody is chosen beforehand: it is the owner's decision. */
export function ShareDialog({ item, onClose }: { item: LearnedItem; onClose: () => void }) {
  const decide = useDecide(item, onClose);
  const [chosen, setChosen] = useState<readonly string[]>([]);
  const toggle = (id: string) => setChosen((c) => (c.includes(id) ? c.filter((x) => x !== id) : [...c, id]));
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("learned.shareTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" busy={decide.isPending} disabled={chosen.length === 0} onClick={() => decide.mutate({ decision: "share", with: [...chosen] })}>
            {t("learned.share")}
          </Button>
        </>
      }
    >
      <div className="stack">
        <p className="learned-text selectable">{lessonText(item)}</p>
        <p className="muted">{t("learned.shareHint")}</p>
        <ul className="learned-people">
          {item.share_with.map((p) => (
            <li key={p.employee_id}>
              <label className="check-row">
                <input type="checkbox" checked={chosen.includes(p.employee_id)} onChange={() => toggle(p.employee_id)} />
                <span>
                  {p.name} <span className="faint">{`${p.title} · ${why(p)}`}</span>
                </span>
              </label>
            </li>
          ))}
        </ul>
      </div>
    </Dialog>
  );
}
