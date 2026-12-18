import { useMutation } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { extensionsApi, type SkillReview } from "@/lib/api-extensions";

/** Copy a skill or package from this computer into review. Nothing in it runs. */
export function SkillInstallDialog({ open, onClose, onStaged }: { open: boolean; onClose: () => void; onStaged: (review: SkillReview) => void }) {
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
      title="Install a skill package"
      description="Skills are written by third parties. AmericanAI copies the files, checks them and shows you what they contain and ask for. Nothing is run, and no employee sees anything until you approve it."
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" type="submit" form="stage-skill" busy={stage.isPending} disabled={path.trim() === ""}>
            Copy and review
          </Button>
        </>
      }
    >
      <form id="stage-skill" className="form" onSubmit={submit}>
        <Field label="Folder or .zip file" hint="The full path on this computer, e.g. C:\Users\you\Downloads\code-review. A folder with a SKILL.md, or a package with aai-package.toml.">
          {(p) => <input className="input mono" value={path} onChange={(e) => setPath(e.target.value)} placeholder="C:\..." {...p} />}
        </Field>
        <p className="muted">Downloading packages from the internet is not available in this version; download them yourself first.</p>
        {stage.error && <ErrorState compact error={stage.error} title="The package was not copied" />}
      </form>
    </Dialog>
  );
}
