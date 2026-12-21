/** Remove a repository from the app. Nothing on the disk or on GitHub is touched, and that is said before it happens. */
import { useState } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, Panel } from "@/components/ui";
import { backendLine } from "@/lib/backendText";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import type { RepoSyncView, RepositoriesApi, RepositoryHold } from "./types";

export function ForgetRepository({ api, view, onForgotten }: { api: RepositoriesApi; view: RepoSyncView; onForgotten: () => void }) {
  const t = useT();
  const name = view.full_name;
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [held, setHeld] = useState<readonly RepositoryHold[]>([]);
  const forget = async () => {
    setBusy(true);
    try {
      const done = await api.forgetRepository(view.repository_id);
      setHeld(done.held_by);
      if (done.held_by.length > 0) return;
      toast("success", t("repositories.forget.done", { name }));
      onForgotten();
    } catch (e) {
      toast("error", t("repositories.forget.failed", { name }), backendLine(e instanceof Error ? e.message : String(e)));
    } finally {
      setBusy(false);
      setAsking(false);
    }
  };
  return (
    <Panel title={t("repositories.forget.title")}>
      <div className="rp-form">
        <p className="muted">{t("repositories.forget.body")}</p>
        {held.length > 0 && <ForgetHeld held={held} />}
        <div className="rp-actions">
          <Button variant="danger-quiet" onClick={() => setAsking(true)}>
            {t("repositories.forget.button")}
          </Button>
        </div>
      </div>
      <ConfirmDialog open={asking} onClose={() => setAsking(false)} onConfirm={() => void forget()} title={t("repositories.forget.ask", { name })} confirmLabel={t("repositories.forget.button")} danger busy={busy}>
        <ForgetFacts />
      </ConfirmDialog>
    </Panel>
  );
}

export function ForgetFacts() {
  const t = useT();
  return (
    <>
      <p>{t("repositories.forget.stays")}</p>
      <p>{t("repositories.forget.goes")}</p>
    </>
  );
}

/** The work that has to end first. */
export function ForgetHeld({ held }: { held: readonly RepositoryHold[] }) {
  const t = useT();
  return (
    <div className="rp-warn" role="alert">
      <strong>{t("repositories.forget.heldTitle")}</strong>
      <p>{t("repositories.forget.heldBody")}</p>
      <ul>
        {held.map((h) => (
          <li key={h.task_id}>
            <Link to={`/tasks/${h.task_id}`}>{h.title}</Link>
          </li>
        ))}
      </ul>
    </div>
  );
}
