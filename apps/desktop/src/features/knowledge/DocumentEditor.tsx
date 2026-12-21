import { useMutation, useQueryClient } from "@tanstack/react-query";
import { FileUp } from "lucide-react";
import { useId, useRef, useState, type ChangeEvent } from "react";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { failText } from "@/components/LoadProblem";
import { Button, Field } from "@/components/ui";
import { knowledgeApi, type Audience, type KnowledgeDocument, type KnowledgeOverview } from "@/lib/api-knowledge";
import { fileToBase64 } from "@/lib/attachments";
import { queryKeys } from "@/lib/events";
import { formatInt } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { ACCEPT_TEXT, READ_LIMIT_BYTES, fileRefusalText, saveRefusalText, type Names } from "@/lib/knowledge";
import { toast } from "@/lib/toast";

interface Props {
  companyId: string;
  /** `null` adds a document. */
  doc: KnowledgeDocument | null;
  names: Names | undefined;
  limits: Pick<KnowledgeOverview, "max_title_chars" | "max_body_chars">;
  onClose: () => void;
}

/** Add or change a document: its name, its text (typed, pasted or from a text file) and who may read it. */
export function DocumentEditor({ companyId, doc, names, limits, onClose }: Props) {
  const client = useQueryClient();
  const formId = useId();
  const picker = useRef<HTMLInputElement>(null);
  const [title, setTitle] = useState(doc?.info.title ?? "");
  const [body, setBody] = useState(doc?.body ?? "");
  const [fileName, setFileName] = useState(doc?.info.file_name ?? null);
  const [kind, setKind] = useState<Audience["kind"]>(doc?.info.audience.kind ?? "company");
  const [department, setDepartment] = useState(doc?.info.audience.kind === "department" ? (doc.info.audience.department ?? "") : "");
  const [chosen, setChosen] = useState<string[]>(doc?.info.audience.kind === "employees" ? doc.info.audience.employees : []);
  const [problem, setProblem] = useState<string | null>(null);
  const [leaving, setLeaving] = useState(false);

  const people = (names?.employees ?? []).filter((e) => e.works);
  // Whoever left the company drops out of the list with the next save.
  const readers = chosen.filter((id) => people.some((p) => p.id === id));
  const audience: Audience = kind === "company" ? { kind } : kind === "department" ? { kind, department: department || null } : { kind, employees: readers };
  const chars = [...body].length;
  const tooLong = chars > limits.max_body_chars;

  // A slip of the mouse must not throw away a long text.
  const changed = title !== (doc?.info.title ?? "") || body !== (doc?.body ?? "");
  const close = () => {
    if (save.isPending) return;
    if (changed) setLeaving(true);
    else onClose();
  };

  const save = useMutation({
    mutationFn: () => knowledgeApi.save(companyId, { replacing: doc ? [doc.info.id, doc.info.version] : null, draft: { title, body, file_name: fileName, audience } }),
    onMutate: () => setProblem(null),
    onSuccess: (r) => {
      void client.invalidateQueries({ queryKey: queryKeys.knowledge(companyId) });
      if (r.status === "refused") {
        setProblem(saveRefusalText(r.refusal));
        return;
      }
      if (r.hidden_values > 0) toast("info", t("knowledge.saved"), plural("knowledge.hiddenValues", r.hidden_values));
      else toast("success", t("knowledge.saved"));
      onClose();
    },
    onError: (e) => setProblem(failText(e)),
  });

  const pick = useMutation({
    mutationFn: async (file: File) => {
      if (file.size > READ_LIMIT_BYTES) return t("attachments.refused.farTooLarge");
      const opened = await knowledgeApi.openFile(file.name, await fileToBase64(file));
      if (opened.status === "refused") return fileRefusalText(opened.refusal);
      setBody(opened.body);
      setFileName(opened.file_name);
      setTitle((now) => (now.trim() === "" ? opened.title : now));
      return null;
    },
    onSuccess: setProblem,
    onError: (e) => setProblem(failText(e)),
  });
  const onPick = (e: ChangeEvent<HTMLInputElement>) => {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (file) pick.mutate(file);
  };

  return (
    <>
      <Dialog
        open
        size="lg"
        onClose={close}
        title={doc ? t("knowledge.editTitle") : t("knowledge.addTitle")}
        footer={
          <>
            {problem && (
              <p className="knowledge-problem" role="alert">
                {problem}
              </p>
            )}
            <Button variant="ghost" onClick={close} disabled={save.isPending}>
              {t("common.cancel")}
            </Button>
            <Button type="submit" form={formId} variant="primary" busy={save.isPending} disabled={tooLong}>
              {t("common.save")}
            </Button>
        </>
      }
    >
      <form
        id={formId}
        className="knowledge-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (!save.isPending) save.mutate();
        }}
      >
        <Field label={t("knowledge.name")}>{(p) => <input className="input" value={title} maxLength={limits.max_title_chars} onChange={(e) => setTitle(e.target.value)} placeholder={t("knowledge.namePlaceholder")} {...p} />}</Field>
        <Field
          label={t("knowledge.text")}
          hint={fileName ? t("knowledge.fromFile", { name: fileName }) : t("knowledge.textHint")}
          error={tooLong ? t("knowledge.refused.tooLong", { count: formatInt(chars), max: formatInt(limits.max_body_chars) }) : undefined}
        >
          {(p) => <textarea className="textarea" rows={10} value={body} onChange={(e) => setBody(e.target.value)} placeholder={t("knowledge.textPlaceholder")} {...p} />}
        </Field>
        <div>
          <input ref={picker} type="file" accept={ACCEPT_TEXT} hidden onChange={onPick} />
          <Button size="sm" icon={FileUp} onClick={() => picker.current?.click()} busy={pick.isPending}>
            {body.trim() === "" ? t("knowledge.useFile") : t("knowledge.replaceWithFile")}
          </Button>
        </div>
        <fieldset className="knowledge-readers">
          <legend className="field-label">{t("knowledge.whoReads")}</legend>
          <Choice name={formId} value="company" now={kind} onChange={setKind} label={t("knowledge.readers.everyone")} />
          <Choice name={formId} value="department" now={kind} onChange={setKind} label={t("knowledge.readers.oneDepartment")} disabled={names?.departments.length === 0} />
          {kind === "department" && (
            <select className="select knowledge-nested" aria-label={t("knowledge.readers.oneDepartment")} value={department} onChange={(e) => setDepartment(e.target.value)}>
              <option value="">{t("knowledge.chooseDepartment")}</option>
              {names?.departments.map((d) => (
                <option key={d.id} value={d.id}>
                  {d.name}
                </option>
              ))}
            </select>
          )}
          <Choice name={formId} value="employees" now={kind} onChange={setKind} label={t("knowledge.readers.chosen")} disabled={names !== undefined && people.length === 0} />
          {kind === "employees" && (
            <div className="knowledge-nested knowledge-people">
              {people.map((e) => (
                <label key={e.id} className="knowledge-choice">
                  <input type="checkbox" checked={readers.includes(e.id)} onChange={(ev) => setChosen(ev.target.checked ? [...readers, e.id] : readers.filter((id) => id !== e.id))} />
                  <span>{e.name}</span>
                </label>
              ))}
            </div>
          )}
        </fieldset>
      </form>
    </Dialog>
    <ConfirmDialog open={leaving} danger onClose={() => setLeaving(false)} onConfirm={onClose} title={t("knowledge.leaveTitle")} confirmLabel={t("knowledge.leave")}>
      <p>{t("knowledge.leaveBody")}</p>
    </ConfirmDialog>
    </>
  );
}

function Choice({ name, value, now, onChange, label, disabled }: { name: string; value: Audience["kind"]; now: Audience["kind"]; onChange: (value: Audience["kind"]) => void; label: string; disabled?: boolean }) {
  return (
    <label className="knowledge-choice">
      <input type="radio" name={name} checked={now === value} onChange={() => onChange(value)} disabled={disabled} />
      <span>{label}</span>
    </label>
  );
}
