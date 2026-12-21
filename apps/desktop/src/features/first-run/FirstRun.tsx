/**
 * The guided start: connect one AI, say what you need help with, start with
 * one employee. It can be skipped and picked up again where it was left.
 * Without an AI the owner can still go on: the company and the employee are
 * made, and the employee's work waits until an AI is connected. With
 * `connectFor` only the first step is shown, to connect one for that employee.
 * Nothing here sends a message: only the owner's click on Send calls an AI.
 */
import { useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui";
import { announce } from "@/lib/announce";
import type { Company, LocalProbe, ProviderDescriptor } from "@/lib/api";
import type { SimpleStarted } from "@/lib/api-simple-start";
import { focusProgrammatically } from "@/lib/focusReturn";
import { t } from "@/lib/i18n";
import { attach, begin, connectDemo, connectKey, connectLocal, type Outcome, type StartBackend } from "./actions";
import { ConnectStep, useConnectPanels, type AccountSlot } from "./ConnectStep";
import { EMPTY_PROGRESS, STEPS, clearProgress, exampleOf, findPick, loadProgress, saveProgress, type StartOption } from "./flow";
import { GoalStep } from "./GoalStep";
import { AttachStep, HireStep } from "./HireStep";
import { LanguageMenu, ProblemNote } from "./parts";
import type { Chosen, LocaleAdapter, Problem, Progress } from "./types";
import "./first-run.css";

export interface FirstRunProps {
  backend: StartBackend;
  locale: LocaleAdapter;
  /** Sign-in cards for the owner's own accounts, in order. */
  accounts?: readonly AccountSlot[];
  models: readonly StartOption[];
  probes: readonly LocalProbe[];
  looking: boolean;
  /** Companies there are already, for what "Start" changes in one of them. */
  companies?: readonly Pick<Company, "name" | "policy">[];
  /** They could not be loaded: tries again. */
  onCompanies?: () => void;
  catalog: readonly ProviderDescriptor[];
  /** Reads the connected models and local servers again. */
  onRefresh: () => Promise<unknown>;
  onFreeKey: () => void;
  onOther: () => void;
  onStarted: (made: SimpleStarted, who: { name: string; title: string; goal: string; demo: boolean; noAi: boolean }) => void;
  onSkip: () => void;
  /** Connect an AI for this employee, made earlier without one, instead of the whole start. */
  connectFor?: { employeeId: string; name: string; practice?: boolean; onConnected: (demo: boolean) => void };
  /** Rendering tests: where to start, and a problem to show. */
  initialProgress?: Progress;
  initialProblem?: Problem;
}

export function FirstRun(props: FirstRunProps) {
  const { backend, models } = props;
  const connectFor = props.connectFor;
  const [progress, setProgress] = useState<Progress>(() => props.initialProgress ?? (connectFor ? EMPTY_PROGRESS : loadProgress()));
  const [busy, setBusy] = useState<string | null>(null);
  const [problem, setProblem] = useState<Problem | null>(props.initialProblem ?? null);
  const [keyTry, setKeyTry] = useState({ n: 0, service: "" });
  /** What "Try again" does. */
  const again = useRef<(() => void) | null>(null);
  const panels = useConnectPanels();
  const heading = useRef<HTMLHeadingElement>(null);
  const first = useRef(true);

  const update = (patch: Partial<Progress>) =>
    setProgress((p) => {
      const next = { ...p, ...patch };
      // Connecting for an employee is a single step, not the start to pick up again.
      if (!connectFor) saveProgress(next);
      return next;
    });

  // A chosen AI that has gone away leaves only the first step to do, unless the owner goes on without one.
  const model = findPick(models, progress.pick);
  const step = connectFor ? (model ? "attach" : "connect") : progress.step === "hire" && !model && !progress.later ? "connect" : progress.step;
  const n = step === "attach" ? 1 : STEPS.indexOf(step) + 1;

  useEffect(() => {
    if (first.current) {
      first.current = false;
      return;
    }
    setProblem(null);
    if (!connectFor) announce(t("firstRun.stepOf", { n, total: STEPS.length }));
    // A step with a text box focuses that itself.
    if (step !== "goal" && heading.current) focusProgrammatically(heading.current);
  }, [step, n, connectFor]);

  const run = async <T,>(id: string, work: () => Promise<Outcome<T>>, done: (value: T) => void) => {
    setBusy(id);
    setProblem(null);
    again.current = () => void run(id, work, done);
    const r = await work();
    setBusy(null);
    if (r.ok) done(r.value);
    else setProblem(r.problem);
  };
  const connected = (pick: Chosen) => void props.onRefresh().then(() => update({ pick, later: false, step: progress.goal.trim() ? "hire" : "goal" }));

  const fix = (what: Problem["fix"]) => {
    setProblem(null);
    if (what === "retry") again.current?.();
    else if (what === "look_again") void props.onRefresh();
    else if (what === "other_key") {
      panels.setKeyOpen(true);
      setKeyTry((k) => ({ ...k, n: k.n + 1 }));
    } else {
      panels.setMoreOpen(true);
      update({ step: "connect" });
    }
  };

  const suggested = { name: t("firstRun.hire.suggestedName"), title: t(`firstRun.role.${exampleOf(progress.goal, (e) => t(`firstRun.example.${e}`))}`), company: t("firstRun.hire.suggestedCompany") };
  const name = progress.name ?? suggested.name;
  const title = progress.title ?? suggested.title;
  const company = progress.company ?? suggested.company;

  const start = (m: StartOption | null) =>
    void run(
      "start",
      () => begin(backend, { company_id: null, company_name: company.trim(), employee_name: name.trim(), employee_title: title.trim(), goal: progress.goal.trim(), ai: m ? m.ai : { kind: "later" } }, m?.asks_plan ? m.account_id : null),
      (made) => {
        clearProgress();
        props.onStarted(made, { name: name.trim(), title: title.trim(), goal: progress.goal.trim(), demo: m?.cost === "test_only", noAi: !m });
      },
    );
  const give = (m: StartOption, to: NonNullable<FirstRunProps["connectFor"]>) =>
    void run(
      "attach",
      () => attach(backend, to.employeeId, m.ai, m.asks_plan ? m.account_id : null),
      () => to.onConnected(m.cost === "test_only"),
    );
  const headline = connectFor ? t(`firstRun.attach.${step === "attach" ? "ready" : "title"}`, { name: connectFor.name }) : t(`firstRun.${step}.title`);
  const lead = connectFor ? t("firstRun.attach.lead", { name: connectFor.name }) : t(`firstRun.${step}.lead`);

  return (
    <section className="start" aria-labelledby="start-heading">
      <header className="start-top">
        {connectFor ? (
          <span />
        ) : (
          <p className="start-count">
            {t("firstRun.stepOf", { n, total: STEPS.length })}
            <span className="start-dots" aria-hidden>
              {STEPS.map((s, i) => (
                <span key={s} data-on={i < n || undefined} />
              ))}
            </span>
          </p>
        )}
        <LanguageMenu adapter={props.locale} />
      </header>

      <h1 id="start-heading" ref={heading} className="start-title">
        {headline}
      </h1>
      <p className="start-lead">{lead}</p>

      {problem && <ProblemNote problem={problem} onFix={fix} />}

      {step === "connect" && (
        <ConnectStep
          key={keyTry.n}
          accounts={props.accounts ?? []}
          models={models}
          probes={props.probes}
          looking={props.looking}
          catalog={props.catalog}
          busy={busy}
          keyOpen={panels.keyOpen}
          moreOpen={panels.moreOpen}
          keyService={keyTry.service}
          onReady={(m) => connected({ accountId: m.account_id, modelId: m.model_id })}
          onLocal={(p) => void run(p.provider, () => connectLocal(backend, p), connected)}
          onKey={(service, key) => {
            setKeyTry((k) => ({ ...k, service: service.kind }));
            void run("key", () => connectKey(backend, service, key), connected);
            // The key is not kept for another try: it is asked for again.
            again.current = () => fix("other_key");
          }}
          onDemo={connectFor?.practice ? undefined : () => void run("demo", () => connectDemo(backend, models, t("firstRun.connect.demoAccount")), connected)}
          onLater={connectFor ? undefined : () => update({ pick: null, later: true, step: progress.goal.trim() ? "hire" : "goal" })}
          onKeyOpen={panels.setKeyOpen}
          onMore={() => panels.setMoreOpen(true)}
          onLookAgain={() => void props.onRefresh()}
          onFreeKey={props.onFreeKey}
          onOther={props.onOther}
        />
      )}
      {step === "goal" && <GoalStep goal={progress.goal} onGoal={(goal) => update({ goal })} onNext={() => update({ step: "hire" })} onBack={() => update({ step: "connect" })} />}
      {step === "attach" && model && connectFor && <AttachStep name={connectFor.name} model={model} busy={busy === "attach"} onUse={() => give(model, connectFor)} onBack={() => update({ pick: null })} />}
      {step === "hire" && (model || progress.later) && (
        <HireStep
          name={name}
          title={title}
          company={company}
          model={model}
          models={models}
          busy={busy === "start"}
          companies={props.companies}
          onCompanies={props.onCompanies}
          onChange={update}
          onModel={(m) => update(m ? { pick: { accountId: m.account_id, modelId: m.model_id }, later: false } : { pick: null, later: true })}
          onStart={() => start(model)}
          onBack={() => update({ step: "goal" })}
        />
      )}

      <footer className="start-foot">
        <Button variant="ghost" size="sm" onClick={props.onSkip}>
          {t(connectFor ? "firstRun.attach.notNow" : "firstRun.skip")}
        </Button>
        <span className="start-note">{t(connectFor ? "firstRun.attach.notNowNote" : "firstRun.skipNote", { name: connectFor?.name ?? "" })}</span>
      </footer>
    </section>
  );
}
