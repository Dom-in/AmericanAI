/**
 * What happens when an employee finishes work in a repository: AmericanAI
 * opens the pull request by itself (the owner's standing permission), or
 * prepares it for a click. Asked when connecting and in the settings; the
 * list says which one is on.
 */
import { useId, useState } from "react";
import { Save } from "lucide-react";
import { Button, Panel, cx } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import type { FinishChoice, RepositoriesApi } from "./types";

/** The two answers. Merging is not one of them. */
export function FinishChoiceField({ value, onChange, branch, disabled }: { value: boolean; onChange: (opensItself: boolean) => void; branch?: string | undefined; disabled?: boolean }) {
  const t = useT();
  const id = useId();
  const options = [
    { itself: false, label: t("pullRequests.choice.prepare"), hint: t("pullRequests.choice.prepareHint") },
    { itself: true, label: t("pullRequests.choice.itself"), hint: branch ? t("pullRequests.choice.itselfHint", { branch }) : t("pullRequests.choice.itselfHintAny") },
  ];
  return (
    <div className="field">
      <span className="field-label" id={`${id}-label`}>
        {t("pullRequests.choice.title")}
      </span>
      <div className="rp-choices" role="radiogroup" aria-labelledby={`${id}-label`}>
        {options.map((o) => (
          <label key={String(o.itself)} className={cx("rp-choice", value === o.itself && "is-picked")}>
            <input type="radio" name={id} checked={value === o.itself} disabled={disabled} onChange={() => onChange(o.itself)} />
            <span className="cell-stack">
              <span>{o.label}</span>
              <span className="muted">{o.hint}</span>
            </span>
          </label>
        ))}
      </div>
    </div>
  );
}

/** Saves the answer and says so; the saved choice, or null when it was refused. */
export async function saveFinishChoice(api: RepositoriesApi, repositoryId: string, opensItself: boolean, t: ReturnType<typeof useT>): Promise<FinishChoice | null> {
  try {
    const saved = await api.setFinishChoice(repositoryId, opensItself);
    toast("success", t(saved.opens_itself ? "pullRequests.choice.savedItself" : "pullRequests.choice.savedPrepare", { name: saved.repository }));
    return saved;
  } catch (e) {
    toast("error", t("pullRequests.choice.saveFailed"), e instanceof Error ? e.message : String(e));
    return null;
  }
}

/** The settings tab's own card, saved apart from the other settings. */
export function FinishChoicePanel({ api, choice, onChanged }: { api: RepositoriesApi; choice: FinishChoice; onChanged: (c: FinishChoice) => void }) {
  const t = useT();
  const [draft, setDraft] = useState(choice.opens_itself);
  const [busy, setBusy] = useState(false);
  if (!choice.has_account) return null;
  const save = async () => {
    setBusy(true);
    const saved = await saveFinishChoice(api, choice.repository_id, draft, t);
    setBusy(false);
    if (saved) onChanged(saved);
  };
  return (
    <Panel title={t("pullRequests.cardTitle")}>
      <div className="rp-form">
        <FinishChoiceField value={draft} onChange={setDraft} branch={choice.work_branch} disabled={busy} />
      </div>
      <div className="rp-actions">
        <Button variant="primary" icon={Save} disabled={draft === choice.opens_itself} busy={busy} onClick={() => void save()}>
          {t("common.save")}
        </Button>
      </div>
    </Panel>
  );
}

/** One short line under "Employees may work here". */
export function FinishLine({ choice }: { choice: FinishChoice | undefined }) {
  const t = useT();
  if (!choice?.selected) return null;
  const key = !choice.has_account ? "noAccount" : choice.opens_itself ? "itself" : "prepare";
  return <div className="rp-sub muted">{t(`pullRequests.line.${key}`)}</div>;
}

/** Shown until the owner answered once, for repositories connected before the choice existed. */
export function FinishNotice({ api, choices, onChanged }: { api: RepositoriesApi; choices: readonly FinishChoice[]; onChanged: (c: FinishChoice) => void }) {
  const t = useT();
  const [busy, setBusy] = useState<string | null>(null);
  const open = choices.filter((c) => c.selected && c.has_account && !c.chosen);
  if (open.length === 0) return null;
  const answer = async (c: FinishChoice, opensItself: boolean) => {
    setBusy(c.repository_id);
    const saved = await saveFinishChoice(api, c.repository_id, opensItself, t);
    setBusy(null);
    if (saved) onChanged(saved);
  };
  return (
    <Panel title={t("pullRequests.notice.title")}>
      <p>{t("pullRequests.notice.body")}</p>
      {open.map((c) => (
        <div key={c.repository_id} className="rp-notice">
          <strong className="selectable">{c.repository}</strong>
          <span className="rp-notice-actions">
            <Button disabled={busy !== null} busy={busy === c.repository_id} onClick={() => void answer(c, true)}>
              {t("pullRequests.choice.itself")}
            </Button>
            <Button disabled={busy !== null} onClick={() => void answer(c, false)}>
              {t("pullRequests.choice.prepare")}
            </Button>
          </span>
        </div>
      ))}
    </Panel>
  );
}
