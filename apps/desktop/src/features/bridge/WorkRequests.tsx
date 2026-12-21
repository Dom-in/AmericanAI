import { Link } from "react-router";
import { Disclosure } from "@/components/Disclosure";
import { Button, Status } from "@/components/ui";
import { bridgeApi, type BridgeStatus, type RequestState, type WorkRequest } from "@/lib/api-bridge";
import { backendLine } from "@/lib/backendText";
import { formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import type { BridgeAction } from "./useBridge";

const TONE: Record<RequestState, "ok" | "warn" | "danger" | "neutral"> = { asking: "warn", running: "ok", done: "ok", failed: "danger", refused: "neutral", stopped: "neutral" };

/** Tasks the main PC sent here. The ones waiting for a yes come before everything else on the page. */
export function WorkRequests({ status: s, action }: { status: BridgeStatus; action: BridgeAction }) {
  const t = useT();
  const open = s.requests.filter((r) => r.state === "asking" || r.state === "running");
  const over = s.requests.filter((r) => !open.includes(r));
  return (
    <>
      {open.map((r) => (
        <OpenRequest key={r.id} r={r} status={s} action={action} />
      ))}
      {over.length > 0 && (
        <Disclosure title={t("bridge.work.last")}>
          <ul className="bridge-safe">
            {over.map((r) => (
              <li key={r.id}>
                {r.task_id ? <Link to={`/tasks/${r.task_id}`}>{r.title}</Link> : r.title || t("bridge.work.hidden", { name: r.device_name })} <Status tone={TONE[r.state]}>{t(`bridge.work.state.${r.state}`)}</Status> {formatRelative(r.created_at)}
                {r.detail && <small> {backendLine(r.detail)}</small>}
              </li>
            ))}
          </ul>
        </Disclosure>
      )}
    </>
  );
}

function OpenRequest({ r, status, action }: { r: WorkRequest; status: BridgeStatus; action: BridgeAction }) {
  const t = useT();
  const asking = r.state === "asking";
  const w = status.work;
  // Left out for people who may not see the company that does it.
  const title = r.title || t("bridge.work.hidden", { name: r.device_name });
  return (
    <section className="bridge-pc" aria-label={title}>
      <header className="bridge-pc-head">
        <h2>{t(asking ? "bridge.work.asking" : "bridge.work.doing", { name: r.device_name })}</h2>
        <Status tone={TONE[r.state]}>{t(`bridge.work.state.${r.state}`)}</Status>
      </header>
      <div className="bridge-task">
        <strong>{title}</strong>
        {!r.title && <small>{formatRelative(r.created_at)}</small>}
        {r.body && <p>{r.body}</p>}
      </div>
      {asking && w?.folder && <p className="bridge-pc-note">{t(w.change_files ? "bridge.work.mayChange" : "bridge.work.mayRead", { folder: w.folder })}</p>}
      <div className="toolbar">
        {asking ? (
          <>
            <Button variant="primary" busy={action.busy} disabled={status.stopped || !status.may_see_work} onClick={() => action.run(() => bridgeApi.workAnswer(r.id, true))}>
              {t("bridge.work.yes")}
            </Button>
            <Button disabled={action.busy || !status.may_see_work} onClick={() => action.run(() => bridgeApi.workAnswer(r.id, false))}>
              {t("bridge.work.no")}
            </Button>
          </>
        ) : (
          <>
            {r.task_id && (
              <Link to={`/tasks/${r.task_id}`} className="btn btn-secondary">
                {t("bridge.work.open")}
              </Link>
            )}
            <Button variant="danger-quiet" busy={action.busy} onClick={() => action.run(() => bridgeApi.workStop(r.id))}>
              {t("app.stop")}
            </Button>
          </>
        )}
      </div>
    </section>
  );
}
