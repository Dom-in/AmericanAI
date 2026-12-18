/**
 * Import a company setup from a bundle file: choose the file, review what it
 * creates (warnings, permissions, every employee's instructions), then import.
 * Nothing is written until Import; everything imported starts paused,
 * disabled or offline (aai-bundle).
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type ChangeEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { bundleApi, type ImportReport, type PlanView } from "@/lib/api-bundle";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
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
          <Button variant="primary" busy={apply.isPending} disabled={!view || leaveOut.isPending} onClick={() => apply.mutate()}>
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
            <ImportReview plan={view.plan} onLeaveOut={leaveOut.isPending || apply.isPending ? undefined : (key) => leaveOut.mutate(key)} />
          </>
        )}
      </div>
    </Dialog>
  );
}
