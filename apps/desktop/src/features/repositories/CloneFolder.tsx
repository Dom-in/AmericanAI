/** Where a repository is downloaded to: a place the owner picks, with the folder that is made there shown in full. */
import { FolderOpen } from "lucide-react";
import { Button, Field } from "@/components/ui";
import { repositoriesApi } from "@/lib/api-repositories";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { suggestClonePath, validateClonePath } from "./logic";

export interface CloneFolderProps {
  /** The full path of the copy; empty until the owner chose. */
  value: string;
  /** The repository's own name, for the folder made in the picked place. */
  name: string;
  /** `place` is what was picked in the dialog; null when the path was typed. */
  onChange: (path: string, place: string | null) => void;
  /** Shown while no folder is chosen. */
  missing?: string | null;
}

export function CloneFolder({ value, name, onChange, missing = null }: CloneFolderProps) {
  const t = useT();
  const wrong = value ? validateClonePath(value) : missing;
  const pick = async () => {
    try {
      const place = await repositoriesApi.pickFolder();
      if (place) onChange(name ? suggestClonePath(place, name) : place, place);
    } catch (e) {
      toast("error", t("repositories.connect.pickFailed"), e instanceof Error ? e.message : String(e));
    }
  };
  return (
    <div className="stack">
      <Field label={t("repositories.connect.cloneInto")} error={wrong} hint={value && !wrong ? t("repositories.connect.makesFolder", { path: value.trim() }) : t("repositories.connect.cloneHint")}>
        {(p) => <input {...p} className="input mono" value={value} spellCheck={false} placeholder={t("repositories.connect.pathPlaceholder")} onChange={(e) => onChange(e.currentTarget.value, null)} />}
      </Field>
      <div>
        <Button size="sm" icon={FolderOpen} onClick={() => void pick()}>
          {t("repositories.connect.pickFolder")}
        </Button>
      </div>
    </div>
  );
}
