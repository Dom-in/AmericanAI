import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Download } from "lucide-react";
import { useState, type FormEvent, type ReactNode } from "react";
import { Link } from "react-router";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { api, type Company } from "@/lib/api";
import { companyDeleteApi } from "@/lib/api-company-delete";
import { sessionApi } from "@/lib/api-session";
import { needsReauthentication } from "@/lib/session";
import { toast } from "@/lib/toast";
import { shownPath } from "@/lib/format";
import { t } from "@/lib/i18n";
import { contentLines, forgetCompany, nameMatches } from "./company-delete";
import "./delete-company.css";

/** How often the dialog looks whether running work has ended. */
const POLL_MS = 2000;

/**
 * Deleting a company: what goes, what stays, stopping what still runs, and the name typed as
 * confirmation. The backend checks everything again; nothing here decides whether it may go.
 */
export function DeleteCompanyDialog({ company, onClose }: { company: Company; onClose: () => void }) {
  const client = useQueryClient();
  const [typed, setTyped] = useState("");
  const [passphrase, setPassphrase] = useState("");
  // Once deleted, the preview is never read again: it would only come back not_found.
  const [gone, setGone] = useState(false);
  const preview = useQuery({
    queryKey: ["company-delete", company.id],
    queryFn: () => companyDeleteApi.preview(company.id),
    gcTime: 0,
    enabled: !gone,
    refetchInterval: (q) => ((q.state.data?.running.length ?? 0) > 0 ? POLL_MS : false),
  });
  const p = preview.data;
  const running = p?.running ?? [];

  const stop = useMutation({ mutationFn: () => companyDeleteApi.stop(company.id), onSuccess: () => void preview.refetch() });
  const save = useMutation({
    mutationFn: () => companyDeleteApi.saveSetup(company.id),
    onSuccess: (file) => file && toast("success", t("companyDelete.setupSaved", { file: file.name })),
    onError: (e) => toast("error", t("companyDelete.setupFailed"), e.message),
  });
  const remove = useMutation({
    mutationFn: async () => {
      const people = await api.orgView(company.id, true);
      return { people: people.employees.map((r) => r.employee.id), outcome: await companyDeleteApi.remove(company.id, typed) };
    },
    onSuccess: ({ people, outcome }) => {
      if (outcome.status === "still_running") {
        void preview.refetch();
        return;
      }
      setGone(true);
      forgetCompany(client, company.id, people);
      toast("success", t("companyDelete.deleted", { name: outcome.name }), outcome.cleanup_pending ? t("companyDelete.cleanupPending") : undefined);
      onClose();
    },
  });
  const reauth = useMutation({
    mutationFn: () => sessionApi.reauthenticate(passphrase),
    onSuccess: () => remove.mutate(),
    onSettled: () => setPassphrase(""),
  });

  const askIdentity = remove.error != null && needsReauthentication(remove.error.message);
  const busy = remove.isPending || reauth.isPending;
  const ready = p !== undefined && running.length === 0 && nameMatches(typed, p.name);
  const close = () => {
    if (!busy) onClose();
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (ready && !busy) remove.mutate();
  };

  return (
    <Dialog
      open
      onClose={close}
      size="lg"
      title={t("companyDelete.title", { name: company.name })}
      description={t("companyDelete.lead")}
      footer={
        <>
          <Button variant="ghost" onClick={close} disabled={busy}>
            {t("common.cancel")}
          </Button>
          <Button variant="danger" type="submit" form="delete-company" disabled={!ready} busy={remove.isPending}>
            {t("companyDelete.confirm")}
          </Button>
        </>
      }
    >
      <form id="delete-company" className="form" onSubmit={submit} noValidate>
        {preview.error && <ErrorState compact error={preview.error} title={t("companyDelete.loadFailed")} onRetry={() => void preview.refetch()} />}
        {preview.isPending && <Skeleton lines={6} />}
        {p && (
          <>
            {running.length > 0 && (
              <div className="note note-warn delete-running" role="status">
                <AlertTriangle size={13} aria-hidden />
                <div className="stack">
                  <strong>{t("companyDelete.running")}</strong>
                  <span>{stop.isSuccess ? t("companyDelete.stopping") : t("companyDelete.runningBody")}</span>
                  <Lines items={running.map((r) => t(`companyDelete.kind.${r.kind}`, { title: r.title }))} />
                  <div>
                    <Button size="sm" onClick={() => stop.mutate()} busy={stop.isPending}>
                      {t("companyDelete.stopAll")}
                    </Button>
                  </div>
                </div>
              </div>
            )}
            {stop.error && <ErrorState compact error={stop.error} title={t("companyDelete.stopFailed")} />}
            {stop.isSuccess && <p className="muted">{t("companyDelete.stopped")}</p>}

            <Part title={t("companyDelete.goes")}>
              <Lines items={contentLines(p.contents)} empty={t("companyDelete.empty")} />
              <Named title={t("companyDelete.connections")} items={p.connections_removed} />
              <Named title={t("companyDelete.automationsOff")} items={p.automations_switched_off} />
            </Part>
            <Part title={t("companyDelete.stays")}>
              <Lines items={[t("companyDelete.staysYours"), t("companyDelete.staysRepositories"), t("companyDelete.staysLog"), ...(p.folder ? [t("companyDelete.staysFolder", { path: shownPath(p.folder) })] : [])]} />
              <Named
                title={t("companyDelete.worktrees", { count: p.worktrees.length })}
                items={p.worktrees.map((w) => `${w.branch} (${w.changed_files === null ? t("companyDelete.unreadable") : t("companyDelete.nFiles", { count: w.changed_files })}): ${w.path}`)}
              />
            </Part>
            <Part title={t("companyDelete.copyFirst")}>
              <p className="muted">{t("companyDelete.copyHint")}</p>
              <div className="toolbar">
                <Button size="sm" icon={Download} onClick={() => save.mutate()} busy={save.isPending}>
                  {t("companyDelete.saveSetup")}
                </Button>
                <Link to="/backups" className="btn btn-secondary btn-sm" onClick={close}>
                  <span>{t("companyDelete.openBackups")}</span>
                </Link>
              </div>
              <Named title={t("companyDelete.setupNotes")} items={save.data?.notes ?? []} />
            </Part>

            <Field label={t("companyDelete.typeName", { name: p.name })}>
              {(f) => <input className="input" autoComplete="off" spellCheck={false} value={typed} onChange={(e) => setTyped(e.target.value)} {...f} />}
            </Field>
            {askIdentity ? (
              <Field label={t("backups.appPassphrase")} hint={t("companyDelete.identityHint")} error={reauth.error?.message ?? null}>
                {(f) => (
                  <div className="toolbar">
                    <input className="input" type="password" autoComplete="current-password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} {...f} />
                    <Button onClick={() => reauth.mutate()} busy={reauth.isPending} disabled={passphrase === "" || !ready}>
                      {t("backups.confirmContinue")}
                    </Button>
                  </div>
                )}
              </Field>
            ) : (
              remove.error && <ErrorState compact error={remove.error} title={t("companyDelete.failed")} />
            )}
          </>
        )}
      </form>
    </Dialog>
  );
}

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="delete-part">
      <h3>{title}</h3>
      {children}
    </section>
  );
}

function Lines({ items, empty }: { items: string[]; empty?: string }) {
  if (items.length === 0) return empty ? <p>{empty}</p> : null;
  return (
    <ul className="delete-lines selectable">
      {items.map((line, i) => (
        <li key={i}>{line}</li>
      ))}
    </ul>
  );
}

/** A heading with the names under it; nothing when there are none. */
function Named({ title, items }: { title: string; items: string[] }) {
  if (items.length === 0) return null;
  return (
    <div>
      <p>{title}</p>
      <Lines items={items} />
    </div>
  );
}
