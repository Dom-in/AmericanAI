import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FlaskConical, Pencil, Play, Plus, ThumbsDown, ThumbsUp, Trash2 } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { Dialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, Field, IconButton, Skeleton } from "@/components/ui";
import { skillTestsApi, type SkillTest, type SkillTestRunView, type SkillTestView, type SkillTester, type TestVerdict } from "@/lib/api-skill-tests";
import { formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { expectsFrom, missing, runOutcome } from "./testLogic";
import "./skill-tests.css";

interface Props {
  packageId: string;
  skill: string;
}

// Under "work", so the list refreshes when a try's task moves on.
const testsKey = ({ packageId, skill }: Props) => ["work", "skill-tests", packageId, skill] as const;

/**
 * "Test": requests the owner keeps for a skill and tries again after an
 * update. A try is an ordinary task for an employee who has the skill, so it
 * can cost money and follows the same limits and approvals as other work.
 */
export function SkillTestsButton(props: Props) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size="sm" icon={FlaskConical} onClick={() => setOpen(true)} aria-label={t("skillTests.openLabel", { skill: props.skill })}>
        {t("skillTests.open")}
      </Button>
      {open && <SkillTestsDialog {...props} onClose={() => setOpen(false)} />}
    </>
  );
}

function SkillTestsDialog({ onClose, ...skill }: Props & { onClose: () => void }) {
  const t = useT();
  const tests = useQuery({ queryKey: testsKey(skill), queryFn: () => skillTestsApi.list(skill.packageId, skill.skill) });
  const testers = useQuery({ queryKey: ["org", "skill-testers", skill.packageId, skill.skill], queryFn: () => skillTestsApi.testers(skill.packageId, skill.skill) });
  const [editing, setEditing] = useState<SkillTest | "new" | null>(null);
  const [employee, setEmployee] = useState("");

  if (editing) return <TestForm skill={skill} test={editing === "new" ? null : editing} onDone={() => setEditing(null)} onClose={onClose} />;

  const list = tests.data ?? [];
  const people = testers.data ?? [];
  const tester = people.find((p) => p.employee_id === employee) ?? people[0];
  const add = (
    <Button variant={list.length === 0 ? "primary" : "secondary"} icon={Plus} onClick={() => setEditing("new")}>
      {t("skillTests.add")}
    </Button>
  );
  return (
    <Dialog
      open
      onClose={onClose}
      size="lg"
      title={t("skillTests.title", { skill: skill.skill })}
      description={t("skillTests.lede")}
      footer={
        <>
          {list.length > 0 && add}
          <Button onClick={onClose}>{t("common.close")}</Button>
        </>
      }
    >
      {tests.error && <ErrorState compact error={tests.error} title={t("skillTests.loadFailed")} onRetry={() => void tests.refetch()} />}
      {tests.isPending && <Skeleton lines={3} />}
      {tests.data && list.length === 0 && (
        <EmptyState compact icon={FlaskConical} title={t("skillTests.emptyTitle")} actions={add}>
          <p>{t("skillTests.emptyBody")}</p>
        </EmptyState>
      )}
      {list.length > 0 && (
        <>
          {testers.error && <ErrorState compact error={testers.error} title={t("skillTests.testersFailed")} onRetry={() => void testers.refetch()} />}
          {testers.data && <TesterChoice people={people} tester={tester} onChange={setEmployee} />}
          <ul className="skill-tests">
            {list.map((v) => (
              <TestRow key={v.test.id} skill={skill} view={v} tester={tester} onEdit={() => setEditing(v.test)} />
            ))}
          </ul>
        </>
      )}
    </Dialog>
  );
}

function TesterChoice({ people, tester, onChange }: { people: SkillTester[]; tester: SkillTester | undefined; onChange: (id: string) => void }) {
  const t = useT();
  if (!tester) return <p className="tone-warn">{t("skillTests.nobody")}</p>;
  return (
    <Field label={t("skillTests.who")} hint={t("skillTests.cost")}>
      {(p) => (
        <select className="select" value={tester.employee_id} onChange={(e) => onChange(e.target.value)} {...p}>
          {people.map((e) => (
            <option key={e.employee_id} value={e.employee_id}>
              {e.name} ({e.company_name})
            </option>
          ))}
        </select>
      )}
    </Field>
  );
}

function TestRow({ skill, view, tester, onEdit }: { skill: Props; view: SkillTestView; tester: SkillTester | undefined; onEdit: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const [removing, setRemoving] = useState(false);
  const { test, runs } = view;
  const refresh = () => void client.invalidateQueries({ queryKey: testsKey(skill) });
  const start = useMutation({
    mutationFn: (who: SkillTester) => skillTestsApi.start(test.id, who.employee_id),
    onSuccess: (s, who) => {
      if (s.not_started) toast("info", t("skillTests.notStarted"), s.not_started);
      else toast("success", t("skillTests.started", { name: who.name }));
    },
    onError: (err) => toast("error", t("skillTests.startFailed"), err.message),
    onSettled: refresh,
  });
  const remove = useMutation({
    mutationFn: () => skillTestsApi.remove(test.id),
    onError: (err) => toast("error", t("skillTests.removeFailed"), err.message),
    onSettled: refresh,
  });
  return (
    <li>
      <div className="skill-test-head">
        <strong>{test.name}</strong>
        <span className="row-actions">
          <Button size="sm" variant="primary" icon={Play} busy={start.isPending} disabled={!tester} onClick={() => tester && start.mutate(tester)} aria-label={t("skillTests.tryLabel", { name: test.name })}>
            {t("skillTests.try")}
          </Button>
          <IconButton icon={Pencil} label={t("skillTests.edit", { name: test.name })} onClick={onEdit} />
          <IconButton icon={Trash2} label={t("skillTests.remove", { name: test.name })} onClick={() => setRemoving(true)} />
        </span>
      </div>
      <p className="muted skill-test-input selectable">{test.input}</p>
      {removing && (
        <div className="skill-test-confirm" role="group" aria-label={t("skillTests.remove", { name: test.name })}>
          <span>{t("skillTests.removeBody")}</span>
          <Button size="sm" variant="ghost" onClick={() => setRemoving(false)} disabled={remove.isPending}>
            {t("common.cancel")}
          </Button>
          <Button size="sm" variant="danger" busy={remove.isPending} onClick={() => remove.mutate()}>
            {t("skillTests.removeConfirm")}
          </Button>
        </div>
      )}
      {runs.length === 0 ? (
        <p className="faint">{t("skillTests.neverTried")}</p>
      ) : (
        <ul className="skill-test-runs">
          {runs.map((r) => (
            <RunRow key={r.run.id} r={r} onChanged={refresh} />
          ))}
        </ul>
      )}
    </li>
  );
}

function RunRow({ r, onChanged }: { r: SkillTestRunView; onChanged: () => void }) {
  const t = useT();
  const outcome = runOutcome(r);
  const gone = missing(r);
  const judge = useMutation({
    mutationFn: (v: TestVerdict) => skillTestsApi.judge(r.run.id, r.run.verdict === v ? null : v),
    onError: (err) => toast("error", t("skillTests.judgeFailed"), err.message),
    onSettled: onChanged,
  });
  return (
    <li>
      <div className="skill-test-head">
        <span>
          {t("skillTests.version", { version: r.run.version })} <span className="faint">{formatRelative(r.run.created_at)}</span>{" "}
          {outcome !== "answered" && <Badge>{t(`skillTests.outcome.${outcome}`)}</Badge>}
          {outcome === "answered" && r.checks.length > 0 && (
            <Badge tone={gone.length === 0 ? "ok" : "warn"}>{gone.length === 0 ? t("skillTests.allFound") : t("skillTests.missing", { items: gone.join(", ") })}</Badge>
          )}
        </span>
        <span className="row-actions">
          {outcome === "answered" && (
            <>
              <IconButton icon={ThumbsUp} label={t("skillTests.good")} active={r.run.verdict === "good"} aria-pressed={r.run.verdict === "good"} disabled={judge.isPending} onClick={() => judge.mutate("good")} />
              <IconButton icon={ThumbsDown} label={t("skillTests.bad")} active={r.run.verdict === "bad"} aria-pressed={r.run.verdict === "bad"} disabled={judge.isPending} onClick={() => judge.mutate("bad")} />
            </>
          )}
          {r.task_status !== null && <Link to={`/tasks/${r.run.task_id}`}>{t("skillTests.openTask")}</Link>}
        </span>
      </div>
      {r.answer !== null && (
        <details>
          <summary>{t("skillTests.answer")}</summary>
          <p className="skill-test-answer selectable">{r.answer}</p>
        </details>
      )}
    </li>
  );
}

function TestForm({ skill, test, onDone, onClose }: { skill: Props; test: SkillTest | null; onDone: () => void; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const [name, setName] = useState(test?.name ?? "");
  const [input, setInput] = useState(test?.input ?? "");
  const [expects, setExpects] = useState(test?.expects.join("\n") ?? "");
  const save = useMutation({
    mutationFn: () => skillTestsApi.save(skill.packageId, skill.skill, test?.id ?? null, { name, input, expects: expectsFrom(expects) }),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: testsKey(skill) });
      onDone();
    },
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={t(test ? "skillTests.editTitle" : "skillTests.addTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={onDone} disabled={save.isPending}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" busy={save.isPending} disabled={name.trim() === "" || input.trim() === ""} onClick={() => save.mutate()}>
            {t("common.save")}
          </Button>
        </>
      }
    >
      <div className="form">
        <Field label={t("skillTests.name")}>{(p) => <input className="input" maxLength={120} value={name} placeholder={t("skillTests.namePlaceholder")} onChange={(e) => setName(e.target.value)} {...p} />}</Field>
        <Field label={t("skillTests.input")} hint={t("skillTests.inputHint")}>
          {(p) => <textarea className="textarea" rows={5} maxLength={8000} value={input} onChange={(e) => setInput(e.target.value)} {...p} />}
        </Field>
        <Field label={t("skillTests.expects")} optional hint={t("skillTests.expectsHint")}>
          {(p) => <textarea className="textarea" rows={3} value={expects} onChange={(e) => setExpects(e.target.value)} {...p} />}
        </Field>
        {save.error && <ErrorState compact error={save.error} title={t("skillTests.saveFailed")} />}
      </div>
    </Dialog>
  );
}
