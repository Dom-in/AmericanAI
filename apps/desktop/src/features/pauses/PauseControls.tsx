/**
 * Pause and resume one scope (company, department or employee), with a reason
 * and a confirmation, and the "Paused" badge. A pause holds new work only:
 * nothing running is cancelled or discarded.
 */
import { Pause, Play } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Badge, Button, Field } from "@/components/ui";
import { MAX_PAUSE_TEXT, type PauseRecord, type PauseScope } from "@/lib/api-pauses";
import { errorText } from "@/lib/i18n/errors";
import { pauseTextProblem } from "@/lib/pauses";
import { toast } from "@/lib/toast";
import { t, useT } from "@/lib/i18n";
import { usePauseChange } from "./usePauses";

/** "Paused", with why on hover and for screen readers. */
export function PausedBadge({ why }: { why: string }) {
  const tt = useT();
  return (
    <Badge tone="warn" title={why}>
      <Pause size={11} aria-hidden />
      {tt("pauses.badge")}
      <span className="sr-only"> ({why})</span>
    </Badge>
  );
}

interface PauseButtonProps {
  scope: PauseScope;
  /** What is paused, for the dialog: "Acme", "Sales", "Ada". */
  name: string;
  /** The active pause on exactly this scope, if any: the button then resumes it. */
  active: PauseRecord | null;
  size?: "sm" | "md";
  disabled?: boolean;
}

export function PauseButton({ scope, name, active, size = "sm", disabled }: PauseButtonProps) {
  const tt = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size={size} icon={active ? Play : Pause} disabled={disabled} onClick={() => setOpen(true)}>
        {active ? tt("pauses.resume") : tt("pauses.pause")}
      </Button>
      {open && <PauseDialog scope={scope} name={name} active={active} onClose={() => setOpen(false)} />}
    </>
  );
}

function PauseDialog({ scope, name, active, onClose }: { scope: PauseScope; name: string; active: PauseRecord | null; onClose: () => void }) {
  const tt = useT();
  const change = usePauseChange();
  const [text, setText] = useState("");
  const [tried, setTried] = useState(false);
  const resuming = active !== null;
  const problem = pauseTextProblem(text, !resuming);
  const fieldError = tried && problem ? tt(`pauses.text.${problem}`, { max: MAX_PAUSE_TEXT }) : null;

  const confirm = () => {
    setTried(true);
    if (problem) return;
    change.mutate(resuming ? { action: "resume", scope, note: text } : { action: "pause", scope, reason: text }, {
      onSuccess: () => {
        toast("success", resuming ? t("pauses.resumed", { name }) : t("pauses.paused", { name }));
        onClose();
      },
    });
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title={resuming ? tt("pauses.resumeTitle", { name }) : tt("pauses.pauseTitle", { name })}
      description={resuming ? tt("pauses.resumeBody") : tt(`pauses.pauseBody.${scope.kind}`)}
      size="sm"
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={change.isPending}>
            {tt("common.cancel")}
          </Button>
          <Button variant="primary" icon={resuming ? Play : Pause} busy={change.isPending} onClick={confirm}>
            {resuming ? tt("pauses.resume") : tt("pauses.pause")}
          </Button>
        </>
      }
    >
      <form
        className="pause-form"
        onSubmit={(e) => {
          e.preventDefault();
          confirm();
        }}
      >
        {active && (
          <p className="muted">
            {tt("pauses.pausedBecause", { reason: active.reason })}
          </p>
        )}
        <Field label={resuming ? tt("pauses.note") : tt("pauses.reason")} optional={resuming} hint={resuming ? tt("pauses.noteHint") : tt("pauses.reasonHint")} error={fieldError}>
          {(p) => <textarea {...p} className="textarea" rows={3} maxLength={MAX_PAUSE_TEXT} value={text} onChange={(e) => setText(e.target.value)} data-autofocus />}
        </Field>
        <p className="pause-form-error" role="alert">
          {change.error ? tt(resuming ? "pauses.resumeFailed" : "pauses.pauseFailed", { reason: errorText(change.error, t) }) : ""}
        </p>
      </form>
    </Dialog>
  );
}
