/**
 * The work-branch dropdown and its confirmation. Remote branches are read on
 * first focus (the backend fetches first). Choosing another branch and pressing
 * Switch (or Enter) shows what it would do; browsing with the arrow keys does nothing (open agent PRs stay on the old branch unless the owner ticks
 * them to be moved) and asks before saving.
 */
import { useEffect, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { ApplySelect, Button, ErrorState, Spinner } from "@/components/ui";
import { toast } from "@/lib/toast";
import { BranchName, Checkbox } from "./common";
import { employeeName, workBranchConfirmation, workBranchPatch } from "./logic";
import type { RepoSyncSettings, RepoSyncView, RepositoriesApi, WorkBranchPreview } from "./types";
import { useT, plural } from "@/lib/i18n";

type Branches = { status: "idle" } | { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; names: string[] };

export interface WorkBranchPickerProps {
  api: RepositoriesApi;
  view: RepoSyncView;
  employees: ReadonlyMap<string, string>;
  onChanged: (after: RepoSyncSettings) => void;
  /** Accessible name; the list shows it as a column header instead. */
  label?: string;
  disabled?: boolean;
}

export function WorkBranchPicker({ api, view, employees, onChanged, label, disabled }: WorkBranchPickerProps) {
  const t = useT();
  const [branches, setBranches] = useState<Branches>({ status: "idle" });
  const [target, setTarget] = useState<string | null>(null);

  const loadBranches = () => {
    if (branches.status === "loading" || branches.status === "ready") return;
    setBranches({ status: "loading" });
    api.remoteBranches(view.repository_id).then(
      (names) => setBranches({ status: "ready", names }),
      (error: unknown) => setBranches({ status: "error", error }),
    );
  };

  const names = branches.status === "ready" ? branches.names : [];
  const options = names.includes(view.work_branch) ? names : [view.work_branch, ...names];

  return (
    <>
      {/* Focus and pointer-down bubble from the select: the branch list is read on first use. */}
      <span className="rp-branch-picker" onFocus={loadBranches} onPointerDown={loadBranches}>
        <ApplySelect
          className="select rp-branch-select"
          label={label ?? t("repositories.list.workBranch")}
          applyLabel={t("repositories.picker.switchEllipsis")}
          value={view.work_branch}
          disabled={disabled}
          onApply={(to) => {
            if (to !== view.work_branch) setTarget(to);
          }}
        >
          {options.map((b) => (
            <option key={b} value={b}>
              {b === view.default_branch ? t("repositories.picker.default", { branch: b }) : b}
            </option>
          ))}
          {branches.status === "loading" && <option disabled>{t("repositories.picker.reading")}</option>}
          {branches.status === "error" && <option disabled>{t("repositories.picker.readFailed")}</option>}
        </ApplySelect>
        {branches.status === "error" && <span className="rp-reason">{t("repositories.picker.readFailedHint")}</span>}
      </span>
      {target !== null && (
        <WorkBranchChangeDialog
          api={api}
          view={view}
          to={target}
          employees={employees}
          onClose={() => setTarget(null)}
          onDone={(after) => {
            setTarget(null);
            onChanged(after);
          }}
        />
      )}
    </>
  );
}

type Preview = { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; preview: WorkBranchPreview };

export function WorkBranchChangeDialog({
  api,
  view,
  to,
  employees,
  onClose,
  onDone,
  initialPreview,
}: {
  api: RepositoriesApi;
  view: RepoSyncView;
  to: string;
  employees: ReadonlyMap<string, string>;
  onClose: () => void;
  onDone: (after: RepoSyncSettings) => void;
  /** A preview already known (tests); otherwise it is asked for. */
  initialPreview?: WorkBranchPreview;
}) {
  const [preview, setPreview] = useState<Preview>(() => (initialPreview ? { status: "ready", preview: initialPreview } : { status: "loading" }));
  const t = useT();
  const [move, setMove] = useState<ReadonlySet<string>>(new Set());
  const [busy, setBusy] = useState(false);

  const repoId = view.repository_id;
  useEffect(() => {
    if (initialPreview) return;
    let live = true;
    api.previewWorkBranch(repoId, to).then(
      (p) => {
        if (live) setPreview({ status: "ready", preview: p });
      },
      (error: unknown) => {
        if (live) setPreview({ status: "error", error });
      },
    );
    return () => {
      live = false;
    };
  }, [api, repoId, to, initialPreview]);

  const confirm = preview.status === "ready" ? workBranchConfirmation(preview.preview) : null;

  const apply = async () => {
    if (!confirm?.allowed) return;
    setBusy(true);
    try {
      const change = await api.setSettings(view.repository_id, workBranchPatch(to, view.default_branch));
      const chosen = [...move];
      if (chosen.length > 0) {
        try {
          const r = await api.confirmRetarget(view.repository_id, chosen);
          toast("success", t("repositories.picker.nowIs", { branch: to }), plural("repositories.picker.willMove", r.branches.length));
        } catch (e) {
          toast("error", t("repositories.picker.moveFailed", { branch: to }), e instanceof Error ? e.message : String(e));
        }
      } else {
        toast("success", t("repositories.picker.nowIs", { branch: to }));
      }
      onDone(change.after);
    } catch (e) {
      toast("error", t("repositories.picker.changeFailed"), e instanceof Error ? e.message : String(e));
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("repositories.picker.dialogTitle", { branch: to })}
      description={t("repositories.picker.dialogDescription", { name: view.full_name })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} autoFocus>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" onClick={() => void apply()} disabled={!confirm?.allowed} busy={busy}>
            {t("repositories.picker.switchTo", { branch: to })}
          </Button>
        </>
      }
    >
      {preview.status === "loading" && <Spinner label={t("repositories.picker.checking")} />}
      {preview.status === "error" && <ErrorState error={preview.error} title={t("repositories.picker.checkFailed")} compact />}
      {confirm && !confirm.allowed && (
        <p className="rp-blocker" role="alert">
          {confirm.blocker}
        </p>
      )}
      {confirm?.allowed && (
        <div className="rp-stack">
          <p>{confirm.summary}</p>
          {confirm.affected.length > 0 && (
            <>
              <p className="muted">{t("repositories.picker.tickToMove", { branch: to })}</p>
              <ul className="rp-affected" aria-label={t("repositories.picker.openWork")}>
                {confirm.affected.map((b) => (
                  <li key={b.branch}>
                    <Checkbox
                      checked={move.has(b.branch)}
                      label={t("repositories.picker.move", { branch: b.branch })}
                      hideLabel
                      onChange={(on) =>
                        setMove((prev) => {
                          const next = new Set(prev);
                          if (on) next.add(b.branch);
                          else next.delete(b.branch);
                          return next;
                        })
                      }
                    />
                    <BranchName name={b.branch} />
                    <span className="muted">{b.pr_number !== null ? t("repositories.prNumber", { n: b.pr_number }) : t("repositories.picker.noPr")}</span>
                    <span className="muted">{employeeName(employees, b.employee_id)}</span>
                  </li>
                ))}
              </ul>
            </>
          )}
        </div>
      )}
    </Dialog>
  );
}
