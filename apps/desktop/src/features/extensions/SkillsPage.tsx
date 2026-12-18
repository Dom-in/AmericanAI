import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, IconButton, Page, Panel, Skeleton, Status, Switch } from "@/components/ui";
import { extensionsApi, type SkillPackageView, type SkillReview } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { PACKAGE_STATUS, VERSION_STATE, permissionItems } from "@/lib/extensions";
import { useCompanies, useSkillPackages } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { SkillAssignments } from "./SkillAssignments";
import { SkillInstallDialog } from "./SkillInstallDialog";
import { SkillReviewDialog } from "./SkillReviewDialog";
import "./extensions.css";

export function SkillsPage() {
  const packages = useSkillPackages();
  const companies = useCompanies();
  const [installing, setInstalling] = useState(false);
  const [review, setReview] = useState<SkillReview | null>(null);
  const names = new Map((companies.data ?? []).map((c) => [c.id, c.name] as const));
  return (
    <Page
      wide
      title="Skills"
      description="Instructions an AI employee can be given for a kind of work. A skill adds no tools or permissions. It reaches an employee only when its package is approved and on, the skill is assigned to them, and both the company and the employee hold its grant."
      actions={
        <Button variant="primary" icon={Plus} onClick={() => setInstalling(true)}>
          Install from this computer
        </Button>
      }
    >
      {packages.error && <ErrorState error={packages.error} title="Skills could not be loaded" onRetry={() => void packages.refetch()} />}
      {packages.isPending && <Skeleton lines={4} />}
      {packages.data && packages.data.length === 0 && <EmptyState title="No skill packages installed" />}
      {packages.data?.map((p) => (
        <PackagePanel key={p.package.id} view={p} names={names} onReview={setReview} />
      ))}
      <SkillInstallDialog
        open={installing}
        onClose={() => setInstalling(false)}
        onStaged={(r) => {
          setInstalling(false);
          void packages.refetch();
          setReview(r);
        }}
      />
      <SkillReviewDialog review={review} onClose={() => setReview(null)} />
    </Page>
  );
}

function PackagePanel({ view, names, onReview }: { view: SkillPackageView; names: ReadonlyMap<string, string>; onReview: (r: SkillReview) => void }) {
  const client = useQueryClient();
  const p = view.package;
  const status = PACKAGE_STATUS[p.status] ?? { label: p.status, tone: "neutral" as const };
  const [confirmRemove, setConfirmRemove] = useState(false);
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.extensions });
  const toggle = useMutation({
    mutationFn: (on: boolean) => extensionsApi.skillPackageSetEnabled(p.id, on),
    onSuccess: (pkg) => {
      refresh();
      toast("success", pkg.enabled ? `${pkg.name} is on` : `${pkg.name} is off`);
    },
    onError: (err) => toast("error", "The package was not changed", err.message),
  });
  const open = useMutation({
    mutationFn: (version: string) => extensionsApi.skillReview(p.id, version),
    onSuccess: onReview,
    onError: (err) => toast("error", "The review could not be opened", err.message),
  });
  const remove = useMutation({
    mutationFn: () => extensionsApi.skillUninstall(p.id),
    onSuccess: () => {
      setConfirmRemove(false);
      refresh();
      toast("success", `${p.name} uninstalled`);
    },
    onError: (err) => {
      setConfirmRemove(false);
      toast("error", "The package was not uninstalled", err.message);
    },
  });
  const granted = permissionItems(view.granted);
  const waiting = view.other_versions.filter((v) => v.state === "pending_review");
  const older = view.other_versions.filter((v) => v.state !== "pending_review");

  return (
    <Panel
      title={
        <>
          {p.name} {p.first_party ? <Badge>Built in</Badge> : <Badge tone="warn">From {p.publisher || "an unknown publisher"} (unverified)</Badge>} <Status tone={status.tone}>{status.label}</Status>
        </>
      }
      flush
      actions={
        <>
          <Switch label="Package on" checked={p.enabled} disabled={toggle.isPending || p.active_version === null} onChange={(on) => toggle.mutate(on)} />
          {!p.first_party && <IconButton icon={Trash2} label={`Uninstall ${p.name}`} onClick={() => setConfirmRemove(true)} />}
        </>
      }
    >
      <div className="panel-body">
        <p className="muted">
          {p.active_version ? `Version ${p.active_version} is installed and approved.` : "No version is installed."}{" "}
          {p.active_version && (granted.length === 0 ? "You granted it nothing beyond its instructions." : `You granted: ${granted.map((g) => g.label).join("; ")}.`)}
        </p>
        {waiting.length > 0 && (
          <div className="row-actions">
            {waiting.map((v) => (
              <Button key={v.version} size="sm" variant="primary" busy={open.isPending} onClick={() => open.mutate(v.version)}>
                Review {v.version}
              </Button>
            ))}
          </div>
        )}
        {older.length > 0 && (
          <p className="faint">
            Other versions:{" "}
            {older.map((v, n) => (
              <span key={v.version}>
                {n > 0 && ", "}
                <button type="button" className="link-btn" onClick={() => open.mutate(v.version)}>
                  {v.version}
                </button>{" "}
                ({VERSION_STATE[v.state]?.label.toLowerCase() ?? v.state}
                {v.reason ? `: ${v.reason}` : ""})
              </span>
            ))}
          </p>
        )}
      </div>
      {view.skills.length === 0 ? (
        p.active_version && <EmptyState compact title="No skills in the installed version" />
      ) : (
        <ul className="fact-list">
          {view.skills.map((s) => (
            <li key={s.skill.name}>
              <span>
                <strong>{s.skill.name}</strong> <span className="mono faint">skill.{p.id}/{s.skill.name}</span>
                <br />
                <span className="muted selectable">{s.description}</span>
                {s.allowed_tools.length > 0 && (
                  <>
                    <br />
                    <span className="faint">Names tools: {s.allowed_tools.join(", ")} (it cannot grant them)</span>
                  </>
                )}
              </span>
              <SkillAssignments packageId={p.id} name={s.skill.name} assignments={view.assignments.filter((a) => a.skill.name === s.skill.name)} names={names} />
            </li>
          ))}
        </ul>
      )}
      <ConfirmDialog open={confirmRemove} onClose={() => setConfirmRemove(false)} onConfirm={() => remove.mutate()} title={`Uninstall ${p.name}?`} confirmLabel="Uninstall" danger busy={remove.isPending}>
        <p>Its files, versions and assignments are deleted and no employee gets its skills. Grants that name them stay and give nothing. To use it again you must install and review it again.</p>
      </ConfirmDialog>
    </Panel>
  );
}
