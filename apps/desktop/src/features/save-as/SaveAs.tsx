/**
 * "Save as…": a conversation or a task written to a file the person chooses. Markdown or a web page;
 * the system save dialog picks the place. Secrets are removed and cost appears only where it is known
 * (the backend decides both; see aai-app save_as).
 */
import { useMutation } from "@tanstack/react-query";
import { FileDown, FileCode, FileText } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, IconButton } from "@/components/ui";
import { failText } from "@/components/LoadProblem";
import { saveAsApi, utcOffsetMinutes, type SaveFormat, type SaveLabels, type SaveTarget } from "@/lib/api-save-as";
import { getLocale, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import "./save-as.css";

/** The file's headings in the app's language. */
export function fileLabels(): SaveLabels {
  const f = (key: string) => t(`saveAs.file.${key}`);
  return {
    language: getLocale(),
    conversation: f("conversation"),
    task: f("task"),
    saved: f("saved"),
    company: f("company"),
    participants: f("participants"),
    messages: f("messages"),
    steps: f("steps"),
    result: f("result"),
    no_result: f("noResult"),
    files: f("files"),
    no_files: f("noFiles"),
    files_incomplete: f("filesIncomplete"),
    cost: f("cost"),
    unknown: f("unknown"),
    at_least: f("atLeast"),
    owner: f("owner"),
    system: f("system"),
    older_left_out: f("olderLeftOut"),
    redacted_note: f("redactedNote"),
  };
}

const FORMATS: readonly { format: SaveFormat; icon: typeof FileText; name: string; hint: string }[] = [
  { format: "markdown", icon: FileText, name: "saveAs.markdown", hint: "saveAs.markdownHint" },
  { format: "html", icon: FileCode, name: "saveAs.html", hint: "saveAs.htmlHint" },
];

interface ChoicesProps {
  intro: string;
  busy: SaveFormat | null;
  onPick: (format: SaveFormat) => void;
}

/** The two kinds of file, each one button, and what the file leaves out. */
export function SaveAsChoices({ intro, busy, onPick }: ChoicesProps) {
  return (
    <div className="stack">
      <p>{intro}</p>
      {FORMATS.map((f) => (
        <div key={f.format} className="save-as-choice">
          <Button icon={f.icon} busy={busy === f.format} disabled={busy !== null && busy !== f.format} onClick={() => onPick(f.format)} aria-describedby={`save-as-${f.format}`}>
            {t(f.name)}
          </Button>
          <p className="muted" id={`save-as-${f.format}`}>
            {t(f.hint)}
          </p>
        </div>
      ))}
      <p className="muted">{t("saveAs.privacy")}</p>
    </div>
  );
}

interface Props {
  target: SaveTarget;
  /** Whose conversation or which task, for the dialog's first line. */
  name: string;
  /** An icon only, for a crowded header. */
  compact?: boolean;
}

/** The "Save as…" button and its dialog. */
export function SaveAsButton({ target, name, compact = false }: Props) {
  const [open, setOpen] = useState(false);
  const save = useMutation({
    mutationFn: (format: SaveFormat) => saveAsApi.save(target, format, fileLabels(), utcOffsetMinutes()),
    onSuccess: (saved) => {
      // Cancelled in the system dialog: stay here, so the other kind can be chosen.
      if (!saved) return;
      setOpen(false);
      toast("success", t("saveAs.saved", { name: saved.name }));
    },
    onError: (e) => toast("error", t("saveAs.failed"), failText(e)),
  });
  const label = t(target.kind === "conversation" ? "saveAs.conversationLabel" : "saveAs.taskLabel");
  const intro = target.kind === "conversation" ? t("saveAs.conversationIntro", { name }) : t("saveAs.taskIntro", { name });

  return (
    <>
      {compact ? (
        <IconButton icon={FileDown} size={16} label={label} onClick={() => setOpen(true)} />
      ) : (
        <Button variant="ghost" icon={FileDown} title={label} onClick={() => setOpen(true)}>
          {t("saveAs.button")}
        </Button>
      )}
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title={t("saveAs.title")}
        size="sm"
        footer={
          <Button onClick={() => setOpen(false)} disabled={save.isPending}>
            {t("common.close")}
          </Button>
        }
      >
        <SaveAsChoices intro={intro} busy={save.isPending ? (save.variables ?? null) : null} onPick={(f) => save.mutate(f)} />
      </Dialog>
    </>
  );
}
