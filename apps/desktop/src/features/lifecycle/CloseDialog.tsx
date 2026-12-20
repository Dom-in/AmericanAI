import { AppWindow, CircleStop, type LucideIcon } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, Spinner } from "@/components/ui";
import type { CloseChoice, ClosePhase, LifecycleStatus } from "@/lib/api-lifecycle";
import { plural, t } from "@/lib/i18n";
import { MAX_NAMES, canRemember, choicesFor, isBusy } from "./closeFlow";
import "./lifecycle.css";

interface Props {
  phase: ClosePhase;
  /** Undefined while it loads. */
  status: LifecycleStatus | undefined;
  busy: CloseChoice | null;
  error: string | null;
  onChoose: (choice: CloseChoice, remember: boolean) => void;
}

/** The question on closing while work runs, and how stopping is going. Pure, so every phase can be rendered without a backend. */
export function CloseDialogView({ phase, status, busy, error, onChoose }: Props) {
  const [remember, setRemember] = useState(false);
  const choices = choicesFor(phase);
  const pick = (c: CloseChoice) => onChoose(c, remember);
  return (
    <Dialog
      open
      onClose={() => pick("cancel")}
      title={t(`lifecycle.title.${phase}`)}
      footer={
        <>
          <Button variant="ghost" onClick={() => pick("cancel")} data-autofocus>
            {t("lifecycle.stay")}
          </Button>
          {choices.includes("quit_now") && (
            <>
              <Button variant="danger" busy={busy === "quit_now"} onClick={() => pick("quit_now")}>
                {t("lifecycle.quitNow")}
              </Button>
              <Button variant="primary" busy={busy === "stop_and_quit"} onClick={() => pick("stop_and_quit")}>
                {t("lifecycle.waitLonger")}
              </Button>
            </>
          )}
        </>
      }
    >
      <div className="confirm-body">
        <WhoIsWorking status={status} />
        {phase === "ask" && (
          <div className="close-choices">
            <Choice icon={AppWindow} title={t("lifecycle.background")} busy={busy === "background"} disabled={busy !== null} onClick={() => pick("background")}>
              {t("lifecycle.backgroundHint")}
              {status && !status.prefs.keep_awake && ` ${t("lifecycle.sleepHint")}`}
            </Choice>
            <Choice icon={CircleStop} title={t("lifecycle.stop")} busy={busy === "stop_and_quit"} disabled={busy !== null} onClick={() => pick("stop_and_quit")}>
              {t("lifecycle.stopHint")}
            </Choice>
          </div>
        )}
        {phase === "stopping" && (
          <p>
            <Spinner label={t("lifecycle.stoppingBody")} />
          </p>
        )}
        {phase === "still_working" && <p>{t("lifecycle.stillBody")}</p>}
        {phase === "stop_failed" && <p>{t("lifecycle.failedBody")}</p>}
        {choices.includes("quit_now") && <p className="field-hint">{t("lifecycle.quitNowHint")}</p>}
        {canRemember(phase, status) && (
          <div>
            <label className="close-remember">
              <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.target.checked)} />
              {t("lifecycle.remember")}
            </label>
            <p className="field-hint">{t("lifecycle.rememberHint")}</p>
          </div>
        )}
        {error && (
          <p role="alert">
            <strong>{t("lifecycle.choiceFailed")}</strong> {error}
          </p>
        )}
      </div>
    </Dialog>
  );
}

function Choice({ icon: Icon, title, busy, disabled, onClick, children }: { icon: LucideIcon; title: string; busy: boolean; disabled: boolean; onClick: () => void; children: ReactNode }) {
  return (
    <button type="button" className="close-choice" disabled={disabled} aria-busy={busy || undefined} onClick={onClick}>
      <Icon size={18} aria-hidden />
      <span>
        <strong>{title}</strong>
        <span className="field-hint">{children}</span>
      </span>
    </button>
  );
}

/** Who is working on what. While locked: how many, no names. */
function WhoIsWorking({ status }: { status: LifecycleStatus | undefined }) {
  if (!status) return null;
  if (!isBusy(status)) return <p>{t("lifecycle.nobody")}</p>;
  const shown = status.working.slice(0, MAX_NAMES);
  const more = status.working_count - shown.length;
  return (
    <div className="close-who">
      {shown.length > 0 ? (
        <ul>
          {shown.map((w, i) => (
            <li key={i}>
              {w.employee && <strong>{w.employee}</strong>}
              <span className="close-task">{w.task}</span>
            </li>
          ))}
          {more > 0 && <li className="muted">{plural("lifecycle.more", more)}</li>}
        </ul>
      ) : (
        status.working_count > 0 && <p>{t("app.employeesWorking", { count: status.working_count })}</p>
      )}
      {status.generating > 0 && <p>{t("app.repliesGenerating", { count: status.generating })}</p>}
    </div>
  );
}
