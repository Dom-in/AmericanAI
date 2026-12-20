/**
 * Import a company setup from a bundle file: choose the file, review what it
 * creates (warnings, permissions, every employee's instructions), then import.
 * Nothing is written until Import; everything imported starts paused,
 * disabled or offline (aai-bundle).
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type ChangeEvent } from "react";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { bundleApi, type ImportReport, type PermissionChange, type PlanView } from "@/lib/api-bundle";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { ImportInputs } from "./ImportInputs";
import { ImportReview } from "./ImportReview";

interface Props {
  onClose: () => void;
  onImported: (report: ImportReport) => void;
}

export function ImportSetupDialog({ onClose, onImported }: Props) {
  const client = useQueryClient();
  const [view, setView] = useState<PlanView | null>(null);
  const [name, setName] = useState("");
  const [fileKey, setFileKey] = useState(0);
  const [accepting, setAccepting] = useState<PermissionChange | null>(null);

  const preview = useMutation({
    mutationFn: async (file: File) => bundleApi.preview(await file.text()),
    onSuccess: (v) => {
      setView(v);
      setName(v.plan.company_name);
    },
  });
  const leaveOut = useMutation({
    mutationFn: (key: string) => bundleApi.exclude(view!.plan_id, key),
    onSuccess: setView,
    onError: (e) => toast("error", t("bundleImport.previewFailed"), e.message),
  });
  const setValue = useMutation({
    mutationFn: ({ key, value }: { key: string; value: string }) => bundleApi.setValue(view!.plan_id, key, value),
    onSuccess: setView,
    onError: (e) => toast("error", t("bundleImport.inputFailed"), e.message),
  });
  const accept = useMutation({
    mutationFn: (changeId: string) => bundleApi.acceptPermission(view!.plan_id, changeId),
    onSuccess: (v) => {
      setAccepting(null);
      setView(v);
    },
    onError: (e) => toast("error", t("bundleImport.acceptFailed"), e.message),
  });
  const apply = useMutation({
    mutationFn: async () => {
      const v = view!;
      const wanted = name.trim();
      if (wanted && wanted !== v.plan.company_name) await bundleApi.rename(v.plan_id, wanted);
      return { report: await bundleApi.apply(v.plan_id), name: wanted || v.plan.company_name };
    },
    onSuccess: ({ report, name: imported }) => {
      void client.invalidateQueries({ queryKey: queryKeys.companies });
      void client.invalidateQueries({ queryKey: queryKeys.work });
      toast("success", t("bundleImport.imported", { name: imported }), t("bundleImport.importedBody"));
      onImported(report);
    },
    onError: (e) => {
      // The backend uses the preview up when applying, so a failed import starts over from the file.
      toast("error", t("bundleImport.importFailed"), `${e.message} ${t("bundleImport.importFailedBody")}`);
      setView(null);
      setFileKey((k) => k + 1);
    },
  });

  const busy = leaveOut.isPending || setValue.isPending || accept.isPending || apply.isPending;
  const missing = view?.missing_inputs.length ?? 0;
  const labels = new Map((view?.plan.items ?? []).map((i) => [i.key, i.label]));

  const onFile = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    setView(null);
    if (file) preview.mutate(file);
  };

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("bundleImport.title")}
      description={t("bundleImport.intro")}
      size="lg"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" busy={apply.isPending} disabled={!view || busy || missing > 0} onClick={() => apply.mutate()}>
            {t("bundleImport.import")}
          </Button>
        </>
      }
    >
      <div className="form">
        <Field label={t("bundleImport.chooseFile")} hint={t("bundleImport.chooseFileHint")}>
          {(a) => <input key={fileKey} {...a} type="file" accept=".json,application/json" className="input" onChange={onFile} disabled={apply.isPending} />}
        </Field>
        {preview.isPending && <Skeleton lines={4} />}
        {preview.error && <ErrorState error={preview.error} title={t("bundleImport.previewFailed")} />}
        {view && (
          <>
            <Field label={t("bundleImport.companyName")}>
              {(a) => <input {...a} className="input" value={name} maxLength={200} onChange={(e) => setName(e.target.value)} />}
            </Field>
            <ImportReview plan={view.plan} onLeaveOut={busy ? undefined : (key) => leaveOut.mutate(key)} onAccept={busy ? undefined : setAccepting} />
            <ImportInputs inputs={view.inputs} labels={labels} onSave={busy ? undefined : (key, value) => setValue.mutate({ key, value })} />
            {missing > 0 && <p className="field-hint">{t("bundleImport.missingInputs", { count: missing })}</p>}
          </>
        )}
      </div>
      <ConfirmDialog
        open={accepting !== null}
        onClose={() => setAccepting(null)}
        onConfirm={() => accepting && accept.mutate(accepting.id)}
        title={t("bundleImport.acceptTitle")}
        confirmLabel={t("bundleImport.accept")}
        danger
        busy={accept.isPending}
      >
        {accepting && (
          <p className="selectable">
            {t("bundleImport.acceptBody", { subject: accepting.subject_label, setting: accepting.setting, requested: accepting.requested, default: accepting.default })}
          </p>
        )}
      </ConfirmDialog>
    </Dialog>
  );
}
