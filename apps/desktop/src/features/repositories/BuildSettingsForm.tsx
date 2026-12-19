/** Build limits for this repository's checks: target folder, parallel builds and the free-disk guard. */
import { Save } from "lucide-react";
import { useState } from "react";
import { Button, Field, Panel } from "@/components/ui";
import { toast } from "@/lib/toast";
import { diskGuardTripped, sameBuild, validateBuild } from "./logic";
import type { BuildSettings, ProjectSetupView, RepoSyncView, RepositoriesApi } from "./types";
import { useT } from "@/lib/i18n";

// ---- Build settings ------------------------------------------------------------------

export function BuildSettingsForm({ api, view, setup, onSetup }: { api: RepositoriesApi; view: RepoSyncView; setup: ProjectSetupView; onSetup: (s: ProjectSetupView) => void }) {
  const t = useT();
  const [draft, setDraft] = useState<BuildSettings>(setup.build);
  const [busy, setBusy] = useState(false);
  const errors = validateBuild(draft);
  const dirty = !sameBuild(draft, setup.build);
  const free = setup.free_disk_gb;

  const save = async () => {
    setBusy(true);
    try {
      const saved = await api.saveBuildSettings(view.repository_id, { ...draft, target_dir: draft.target_dir?.trim() || null });
      onSetup({ ...setup, build: saved });
      setDraft(saved);
      toast("success", t("repositories.build.saved"));
    } catch (e) {
      toast("error", t("repositories.build.saveFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Panel title={t("repositories.build.title")}>
      <div className="rp-form">
        <Field label={t("repositories.build.folder")} optional error={errors.target_dir ?? null} hint={t("repositories.build.folderHint")}>
          {(p) => <input {...p} className="input mono" value={draft.target_dir ?? ""} placeholder={t("repositories.build.folderPlaceholder")} spellCheck={false} onChange={(e) => setDraft({ ...draft, target_dir: e.currentTarget.value || null })} />}
        </Field>
        <Field label={t("repositories.build.parallel")} error={errors.max_parallel_builds ?? null} hint={t("repositories.build.parallelHint")}>
          {(p) => <input {...p} className="input rp-num-input" type="number" min={1} max={16} step={1} value={draft.max_parallel_builds} onChange={(e) => setDraft({ ...draft, max_parallel_builds: e.currentTarget.valueAsNumber })} />}
        </Field>
        <Field
          label={t("repositories.build.disk")}
          error={errors.min_free_disk_gb ?? null}
          hint={free !== null ? t("repositories.build.freeNow", { free }) : t("repositories.build.diskHint")}
        >
          {(p) => <input {...p} className="input rp-num-input" type="number" min={0} step={1} value={draft.min_free_disk_gb} onChange={(e) => setDraft({ ...draft, min_free_disk_gb: e.currentTarget.valueAsNumber })} />}
        </Field>
        {diskGuardTripped(draft, free) && <p className="rp-warn" role="alert">{t("repositories.build.refused", { free: free ?? 0 })}</p>}
      </div>
      <div className="rp-actions">
        <Button variant="ghost" disabled={!dirty || busy} onClick={() => setDraft(setup.build)}>
          {t("repositories.discard")}
        </Button>
        <Button variant="primary" icon={Save} disabled={!dirty || Object.keys(errors).length > 0} busy={busy} onClick={() => void save()}>
          {t("repositories.build.save")}
        </Button>
      </div>
    </Panel>
  );
}
