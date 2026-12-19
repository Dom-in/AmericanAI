import { useMutation } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { extensionsApi, type SkillReview } from "@/lib/api-extensions";
import { useT } from "@/lib/i18n";

/** Copy a skill or package from this computer into review. Nothing in it runs. */
export function SkillInstallDialog({ open, onClose, onStaged }: { open: boolean; onClose: () => void; onStaged: (review: SkillReview) => void }) {
  const t = useT();
  const [path, setPath] = useState("");
  const stage = useMutation({
    mutationFn: (p: string) => extensionsApi.skillStage(p),
    onSuccess: (review) => {
      setPath("");
      onStaged(review);
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (path.trim() !== "") stage.mutate(path.trim());
  };
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={t("extensions.installTitle")}
      description={t("extensions.installDescription")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="stage-skill" busy={stage.isPending} disabled={path.trim() === ""}>
            {t("extensions.copyReview")}
          </Button>
        </>
      }
    >
      <form id="stage-skill" className="form" onSubmit={submit}>
        <Field label={t("extensions.folderOrZip")} hint={t("extensions.folderHint")}>
          {(p) => <input className="input mono" value={path} onChange={(e) => setPath(e.target.value)} placeholder="C:\..." {...p} />}
        </Field>
        <p className="muted">{t("extensions.noDownload")}</p>
        {stage.error && <ErrorState compact error={stage.error} title={t("extensions.copyFailed")} />}
      </form>
    </Dialog>
  );
}
