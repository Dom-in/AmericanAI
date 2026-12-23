import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { GraduationCap, Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, IconButton, Page, Panel, Skeleton, Status, Switch } from "@/components/ui";
import { extensionsApi, type SkillInfo, type SkillPackageView, type SkillReview } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { PACKAGE_STATUS, VERSION_STATE, permissionItems } from "@/lib/extensions";
import { EarlierVersionsButton } from "@/features/skill-versions/EarlierVersions";
import { SkillTestsButton } from "@/features/skill-versions/SkillTests";
import { useCompanies, useSkillPackages } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { SkillAssignments } from "./SkillAssignments";
import { SkillInstallDialog } from "./SkillInstallDialog";
import { SkillProposalsPanel } from "./SkillProposalsPanel";
import { isOfficialPackage } from "@/features/marketplace/skills/logic";
import { marketKeys, skillMarketApi } from "@/features/marketplace/skills/api";
import { detailsAreForeign, ownSkillSummaries } from "@/features/marketplace/localized";
import { hasBackend } from "@/lib/api";
import { SkillReviewDialog } from "./SkillReviewDialog";
import "./extensions.css";
import { useLocale, useT } from "@/lib/i18n";

export function SkillsPage() {
  const t = useT();
  const packages = useSkillPackages();
  const companies = useCompanies();
  const [installing, setInstalling] = useState(false);
  const [review, setReview] = useState<SkillReview | null>(null);
  const names = new Map((companies.data ?? []).map((c) => [c.id, c.name] as const));
  // RivoBot's own skills have their one-line summary in every language; the Marketplace list has them.
  const locale = useLocale();
  const market = useQuery({ queryKey: marketKeys.marketplace, queryFn: skillMarketApi.marketplace, enabled: detailsAreForeign(locale) && hasBackend() });
  const translated = ownSkillSummaries(market.data?.items ?? [], locale);
  const installButton = (
    <Button variant="primary" icon={Plus} onClick={() => setInstalling(true)}>
      {t("extensions.installFromComputer")}
    </Button>
  );
  return (
    <Page
      wide
      title={t("extensions.skillsTitle")}
      description={t("extensions.skillsDescription")}
      actions={packages.data && packages.data.length > 0 ? installButton : undefined}
    >
      <SkillProposalsPanel />
      {packages.error && <ErrorState error={packages.error} title={t("extensions.skillsLoadFailed")} onRetry={() => void packages.refetch()} />}
      {packages.isPending && <Skeleton lines={4} />}
      {packages.data && packages.data.length === 0 && (
        <EmptyState icon={GraduationCap} title={t("extensions.noPackages")} actions={installButton}>
          {t("extensions.noPackagesBody")}
        </EmptyState>
      )}
      {packages.data?.map((p) => (
        <PackagePanel key={p.package.id} view={p} names={names} translated={translated} onReview={setReview} />
      ))}
      {packages.data && packages.data.length > 0 && (
        <MoreOptions label={t("extensions.skillsRulesTitle")}>
          <p className="muted">{t("extensions.skillsRules")}</p>
        </MoreOptions>
      )}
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

/**
 * A skill's name on this page: a built-in skill's `display-name` (the slug stays its id, for
 * installed copies and permissions), any other skill's slug as before.
 */
export function skillTitle(firstParty: boolean, s: Pick<SkillInfo, "skill" | "metadata">): string {
  const shown = firstParty ? s.metadata?.["display-name"]?.trim() : undefined;
  return shown || s.skill.name;
}

/** The name employees' permissions use for a skill. */
const toolId = (packageId: string, skill: string) => `skill.${packageId}/${skill}`;

function PackagePanel({ view, names, translated, onReview }: { view: SkillPackageView; names: ReadonlyMap<string, string>; translated: ReadonlyMap<string, string>; onReview: (r: SkillReview) => void }) {
  const t = useT();
  const client = useQueryClient();
  const p = view.package;
  const status = PACKAGE_STATUS[p.status] ?? { label: p.status, tone: "neutral" as const };
  const [confirmRemove, setConfirmRemove] = useState(false);
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.extensions });
  const toggle = useMutation({
    mutationFn: (on: boolean) => extensionsApi.skillPackageSetEnabled(p.id, on),
    onSuccess: (pkg) => {
      refresh();
      toast("success", t(pkg.enabled ? "extensions.packageIsOn" : "extensions.packageIsOff", { name: pkg.name }));
    },
    onError: (err) => toast("error", t("extensions.packageNotChanged"), err.message),
  });
  const open = useMutation({
    mutationFn: (version: string) => extensionsApi.skillReview(p.id, version),
    onSuccess: onReview,
    onError: (err) => toast("error", t("extensions.reviewNotOpened"), err.message),
  });
  const remove = useMutation({
    mutationFn: () => extensionsApi.skillUninstall(p.id),
    onSuccess: () => {
      setConfirmRemove(false);
      refresh();
      toast("success", t("extensions.uninstalled", { name: p.name }));
    },
    onError: (err) => {
      setConfirmRemove(false);
      toast("error", t("extensions.uninstallFailed"), err.message);
    },
  });
  const granted = permissionItems(view.granted);
  const waiting = view.other_versions.filter((v) => v.state === "pending_review");
  const older = view.other_versions.filter((v) => v.state !== "pending_review");

  return (
    <Panel
      title={
        <>
          {p.name} {p.first_party ? <Badge>{t("extensions.builtIn")}</Badge> : isOfficialPackage(p.id) ? <Badge tone="ok">{t("marketplace.provenance.official")}</Badge> : <Badge tone="warn">{t("extensions.fromPublisher", { publisher: p.publisher || t("extensions.unknownPublisher") })}</Badge>} <Status tone={status.tone}>{status.label}</Status>
        </>
      }
      flush
      actions={
        <>
          <Switch label={t("extensions.packageOn")} checked={p.enabled} disabled={toggle.isPending || p.active_version === null} onChange={(on) => toggle.mutate(on)} />
          {!p.first_party && <IconButton icon={Trash2} label={t("extensions.uninstallLabel", { name: p.name })} onClick={() => setConfirmRemove(true)} />}
        </>
      }
    >
      <div className="panel-body">
        <p className="muted">
          {p.active_version ? t("extensions.versionInstalled", { version: p.active_version }) : t("extensions.noVersion")}{" "}
          {p.active_version && (granted.length === 0 ? t("extensions.grantedNothing") : t("extensions.grantedList", { items: granted.map((g) => g.label).join("; ") }))}
        </p>
        {waiting.length > 0 && (
          <div className="row-actions">
            {waiting.map((v) => (
              <Button key={v.version} size="sm" variant="primary" busy={open.isPending} onClick={() => open.mutate(v.version)}>
                {t("extensions.reviewVersion", { version: v.version })}
              </Button>
            ))}
          </div>
        )}
        {!p.first_party && older.some((v) => v.state === "superseded") && <EarlierVersionsButton packageId={p.id} packageName={p.name} />}
        {older.length > 0 && (
          <p className="faint">
            {t("extensions.otherVersions")}{" "}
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
        p.active_version && <EmptyState compact title={t("extensions.noSkillsInstalled")} />
      ) : (
        <ul className="fact-list">
          {view.skills.map((s) => (
            <li key={s.skill.name}>
              <span>
                <strong title={toolId(p.id, s.skill.name)}>{skillTitle(p.first_party, s)}</strong>
                <br />
                <span className="muted selectable">{translated.get(`${p.id}/${s.skill.name}`) ?? s.description}</span>
                {s.allowed_tools.length > 0 && (
                  <>
                    <br />
                    <span className="faint">{t("extensions.namesTools", { tools: s.allowed_tools.join(", ") })}</span>
                  </>
                )}
                <br />
                <SkillTestsButton packageId={p.id} skill={s.skill.name} />
              </span>
              <SkillAssignments packageId={p.id} name={s.skill.name} assignments={view.assignments.filter((a) => a.skill.name === s.skill.name)} names={names} />
            </li>
          ))}
        </ul>
      )}
      <ConfirmDialog open={confirmRemove} onClose={() => setConfirmRemove(false)} onConfirm={() => remove.mutate()} title={t("extensions.uninstallTitle", { name: p.name })} confirmLabel={t("extensions.uninstall")} danger busy={remove.isPending}>
        <p>{t("extensions.uninstallBody")}</p>
      </ConfirmDialog>
    </Panel>
  );
}
