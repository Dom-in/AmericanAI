import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button } from "@/components/ui";
import type { OutcomeLimits, OutcomeView } from "@/lib/api-outcomes";
import { useT } from "@/lib/i18n";
import { draftOf, limitsOf } from "@/lib/outcomes";
import { MainLimits, MoreLimits } from "./LimitsFields";

/** Change a job's limits while it runs. Raising them is the owner's alone; Rust checks it. */
export function LimitsDialog({ job, onSave, onClose }: { job: OutcomeView; onSave: (limits: OutcomeLimits) => void; onClose: () => void }) {
  const t = useT();
  const [draft, setDraft] = useState(() => draftOf(job));
  const [touched, setTouched] = useState(false);
  const limits = limitsOf(draft, job.deadline);
  const deadlineOk = limitsOf({ ...draft, dollars: "1" }, job.deadline) !== null;
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("outcomes.changeLimits")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="outcome-limits">
            {t("common.save")}
          </Button>
        </>
      }
    >
      <form
        id="outcome-limits"
        className="form"
        onSubmit={(e) => {
          e.preventDefault();
          setTouched(true);
          if (limits) onSave(limits);
        }}
      >
        <MainLimits draft={draft} onChange={setDraft} touched={touched} deadlineOk={deadlineOk} />
        <MoreLimits draft={draft} onChange={setDraft} />
      </form>
    </Dialog>
  );
}
