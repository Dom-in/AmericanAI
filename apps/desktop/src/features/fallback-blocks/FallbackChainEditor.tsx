/**
 * Fallback chain editor: one employee's chain of snap-together blocks.
 * Try blocks run top to bottom; condition chips say which problems move on to
 * the next block; the chain ends with Ask me or Stop.
 *
 * All data comes through the `api` prop (see types.ts and README.md). Nothing
 * is shown until it has arrived; there is no sample data.
 */
import { Building2, Redo2, Save, Sparkles, Undo2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { useAnnounce } from "@/components/Announcer";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, ErrorState, IconButton, Kbd, Skeleton } from "@/components/ui";
import { plural, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { modelReason } from "@/lib/modelReasons";
import { ChainBlock, ConditionsHelp, IssueItem } from "./ChainBlock";
import {
  DEFAULT_WAIT_SECONDS,
  KEYBOARD_HINTS,
  TIER_LABEL,
  canRedo,
  canUndo,
  chainChange,
  carryVerdicts,
  chainKey,
  createHistory,
  describeStep,
  diffChains,
  dropTarget,
  insertStep,
  insertionIndex,
  isEnd,
  keyboardHintText,
  makeId,
  moveStep,
  normaliseSteps,
  pushHistory,
  redo,
  removeStep,
  removedMessage,
  saveReadiness,
  tryFromOption,
  undo,
  updateStep,
  validateChain,
  warnedSteps,
  type DiffEntry,
  type History,
} from "./logic";
import { Palette } from "./Palette";
import { ProposalPanel } from "./ProposalPanel";
import type { ChainStep, EligibilityReport, EmployeeSummary, FallbackChain, FallbackChainApi, ModelOption, SaveResult } from "./types";
import "./fallback-blocks.css";

export interface FallbackChainEditorProps {
  api: FallbackChainApi;
  employeeId: string;
  /** Called after a successful save, for example to refresh other views. */
  onSaved?: (result: SaveResult) => void;
  /** Called with the whole chain after every edit (add, move, remove, change, undo, redo, accepted proposal), before any save. */
  onChange?: (chain: FallbackChain) => void;
  /** Hide "Apply to whole company", e.g. while the employee's company does not exist yet. */
  hideApplyToCompany?: boolean;
}

type Load =
  | { status: "loading" }
  | { status: "error"; error: unknown }
  | { status: "ready"; employee: EmployeeSummary; models: ModelOption[]; steps: ChainStep[]; version: number | null };

export function FallbackChainEditor({ api, employeeId, onSaved, onChange, hideApplyToCompany }: FallbackChainEditorProps) {
  const t = useT();
  const [load, setLoad] = useState<Load>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let live = true;
    setLoad({ status: "loading" });
    Promise.all([api.getChain(employeeId), api.listModels()]).then(
      ([ctx, models]) => {
        if (live) setLoad({ status: "ready", employee: ctx.employee, models, steps: normaliseSteps(ctx.chain?.steps ?? []), version: ctx.version });
      },
      (error: unknown) => {
        if (live) setLoad({ status: "error", error });
      },
    );
    return () => {
      live = false;
    };
  }, [api, employeeId, attempt]);

  if (load.status === "loading") return <Skeleton lines={4} />;
  if (load.status === "error") return <ErrorState error={load.error} title={t("fallbackBlocks.loadError")} onRetry={() => setAttempt((n) => n + 1)} />;
  return <ChainEditorBody key={employeeId} api={api} employee={load.employee} models={load.models} initialSteps={load.steps} initialVersion={load.version} onSaved={onSaved} onChange={onChange} hideApplyToCompany={hideApplyToCompany} />;
}

export interface ChainEditorBodyProps {
  api: FallbackChainApi;
  employee: EmployeeSummary;
  models: ModelOption[];
  initialSteps: ChainStep[];
  /** Version of the saved chain (`ChainContext.version`); null when none is saved. Sent back as the expected version on save. */
  initialVersion?: number | null;
  /** A report already known for `initialSteps` (tests and server rendering); otherwise one is requested. */
  initialEligibility?: EligibilityReport | null;
  onSaved?: ((result: SaveResult) => void) | undefined;
  /** See FallbackChainEditorProps.onChange. */
  onChange?: ((chain: FallbackChain) => void) | undefined;
  hideApplyToCompany?: boolean | undefined;
}

interface Drag {
  id: string;
  from: number;
  to: number;
  startY: number;
  dy: number;
  midpoints: number[];
}

type Proposal = { status: "idle" } | { status: "loading" } | { status: "ready"; steps: ChainStep[]; diff: DiffEntry[]; summary: string | null };

/** The editor once data has arrived. Exported for tests. */
export function ChainEditorBody({ api, employee, models, initialSteps, initialVersion = null, initialEligibility = null, onSaved, onChange, hideApplyToCompany = false }: ChainEditorBodyProps) {
  const t = useT();
  const [history, setHistory] = useState<History<ChainStep[]>>(() => createHistory(initialSteps));
  const steps = history.present;
  const key = chainKey(steps);
  const [savedKey, setSavedKey] = useState(() => chainKey(initialSteps));
  const [version, setVersion] = useState<number | null>(initialVersion);
  const [eligibility, setEligibility] = useState<{ key: string; steps: ChainStep[]; report: EligibilityReport } | null>(() =>
    initialEligibility ? { key: chainKey(initialSteps), steps: initialSteps, report: initialEligibility } : null,
  );
  const [eligibilityError, setEligibilityError] = useState<unknown>(null);
  const [focused, setFocused] = useState<number | null>(null);
  const [focusRequest, setFocusRequest] = useState<{ id: string } | null>(null);
  const [search, setSearch] = useState("");
  const [drag, setDrag] = useState<Drag | null>(null);
  const [proposal, setProposal] = useState<Proposal>({ status: "idle" });
  const [confirmCompany, setConfirmCompany] = useState(false);
  const [confirmWarned, setConfirmWarned] = useState(false);
  const [saving, setSaving] = useState<"employee" | "company" | null>(null);
  const [lastResult, setLastResult] = useState<SaveResult | null>(null);
  const blockRefs = useRef(new Map<string, HTMLDivElement>());
  const searchRef = useRef<HTMLInputElement>(null);

  // Report every edit to the owner of the chain (not the initial chain).
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const reportedKey = useRef(key);
  useEffect(() => {
    const change = chainChange(reportedKey.current, steps, employee.id);
    if (!change) return;
    reportedKey.current = change.key;
    onChangeRef.current?.(change.chain);
    // `steps` is captured through `key`.
  }, [key, employee.id]);

  // Spoken through the app's persistent live regions (the shell's, or the open dialog's).
  const announce = useAnnounce();

  // Eligibility is decided by the backend; ask again (debounced) whenever the chain changes.
  useEffect(() => {
    if (eligibility?.key === key) return;
    if (!steps.some((s) => s.type === "try")) return;
    let live = true;
    const chain: FallbackChain = { version: 1, employee_id: employee.id, steps };
    const timer = setTimeout(() => {
      api.checkEligibility(employee.id, chain).then(
        (report) => {
          if (!live) return;
          setEligibility({ key, steps: chain.steps, report });
          setEligibilityError(null);
        },
        (error: unknown) => {
          if (live) setEligibilityError(error);
        },
      );
    }, 250);
    return () => {
      live = false;
      clearTimeout(timer);
    };
    // `steps` is captured through `key`, which changes whenever its content does.
  }, [api, employee.id, key]);

  useEffect(() => {
    if (!focusRequest) return;
    blockRefs.current.get(focusRequest.id)?.focus();
    setFocusRequest(null);
  }, [focusRequest, steps]);

  const fresh = eligibility?.key === key;
  // A stale report still shows its verdicts for blocks that did not change; edited and new blocks show "Checking".
  const report = useMemo(() => (eligibility == null ? null : fresh ? eligibility.report : carryVerdicts(eligibility.report, eligibility.steps, steps)), [eligibility, fresh, steps]);
  const issues = useMemo(() => validateChain(steps, models, report), [steps, models, report]);
  const readiness = saveReadiness(steps, issues, report, fresh);
  const warned = useMemo(() => warnedSteps(steps, report, models), [steps, report, models]);
  const dirty = key !== savedKey;
  const chainIssues = issues.filter((i) => i.stepId === null);

  const commit = useCallback((next: ChainStep[], message: string | null, focusId: string | null = null, coalesce: string | null = null) => {
    setHistory((h) => pushHistory(h, next, coalesce));
    if (message) announce(message);
    if (focusId) setFocusRequest({ id: focusId });
  }, [announce]);

  // ---- Operations ---------------------------------------------------------------

  const move = (index: number, delta: -1 | 1) => {
    const step = steps[index];
    if (!step) return;
    const next = moveStep(steps, index, index + delta);
    if (next === steps) {
      announce(delta < 0 ? t("fallbackBlocks.atTop") : t("fallbackBlocks.cannotMoveBelowEnd"));
      return;
    }
    const at = next.indexOf(step);
    setFocused(at);
    commit(next, t("fallbackBlocks.movedTo", { block: describeStep(step, models), n: at + 1, total: next.length }), step.id);
  };

  const remove = (index: number) => {
    const step = steps[index];
    if (!step) return;
    const next = removeStep(steps, index);
    const neighbour = next[Math.min(index, next.length - 1)];
    setFocused(neighbour ? next.indexOf(neighbour) : null);
    commit(next, removedMessage(describeStep(step, models)), neighbour?.id ?? null);
  };

  const insert = (step: ChainStep) => {
    let base = steps;
    // A first Try block gets an "Ask me" end so the chain is complete straight away.
    if (base.length === 0 && step.type === "try") base = [{ id: makeId(), type: "ask_owner" }];
    const result = insertStep(base, insertionIndex(base, focused), step);
    setFocused(result.index);
    commit(result.steps, t("fallbackBlocks.addedAt", { block: describeStep(step, models), n: result.index + 1, total: result.steps.length }), step.id);
  };

  const change = (next: ChainStep, coalesce: string | null) => {
    commit(
      updateStep(steps, next.id, () => next),
      null,
      null,
      coalesce,
    );
  };

  const doUndo = () => {
    if (!canUndo(history)) return announce(t("fallbackBlocks.nothingToUndo"));
    setHistory(undo);
    announce(t("fallbackBlocks.undone"));
  };
  const doRedo = () => {
    if (!canRedo(history)) return announce(t("fallbackBlocks.nothingToRedo"));
    setHistory(redo);
    announce(t("fallbackBlocks.redone"));
  };

  // Blocks only advice is against need one confirmation, which the save then records with the warnings.
  const saveEmployee = () => (warned.length > 0 ? setConfirmWarned(true) : void save("employee"));

  const save = async (scope: "employee" | "company", acceptWarnings = false) => {
    if (!readiness.ok) return;
    setSaving(scope);
    try {
      const result = await api.saveChain(employee.id, { version: 1, employee_id: employee.id, steps }, scope, version, acceptWarnings);
      setSavedKey(key);
      if (result.version !== undefined) setVersion(result.version);
      setLastResult(result);
      const skipped = result.skipped.length;
      const title = scope === "company" ? plural("fallbackBlocks.appliedTo", result.saved) : t("fallbackBlocks.savedFor", { name: employee.name });
      announce(skipped > 0 ? t("fallbackBlocks.savedSkipped", { title, count: skipped }) : t("fallbackBlocks.savedSentence", { title }));
      toast("success", title, skipped > 0 ? t("fallbackBlocks.skippedToast", { count: skipped }) : undefined);
      onSaved?.(result);
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      announce(t("fallbackBlocks.saveFailed", { message }));
      toast("error", t("fallbackBlocks.saveError"), message);
    } finally {
      setSaving(null);
      setConfirmCompany(false);
      setConfirmWarned(false);
    }
  };

  const propose = async () => {
    setProposal({ status: "loading" });
    try {
      const p = await api.proposeChain(employee.id);
      const proposed = normaliseSteps(p.steps);
      const reasons: Record<string, string> = {};
      // normaliseSteps keeps ids unless they collide; carry reasons over by position.
      p.steps.forEach((s, i) => {
        const r = p.reasons[s.id];
        const id = proposed[i]?.id;
        if (r && id) reasons[id] = r;
      });
      setProposal({ status: "ready", steps: proposed, diff: diffChains(steps, { steps: proposed, reasons, summary: p.summary }), summary: p.summary });
      announce(t("fallbackBlocks.proposalReady"));
    } catch (error) {
      setProposal({ status: "idle" });
      const message = error instanceof Error ? error.message : String(error);
      announce(t("fallbackBlocks.autoFailed", { message }));
      toast("error", t("fallbackBlocks.autoFailedTitle"), message);
    }
  };

  const acceptProposal = () => {
    if (proposal.status !== "ready") return;
    commit(proposal.steps, t("fallbackBlocks.proposalApplied"), proposal.steps[0]?.id ?? null);
    setFocused(0);
    setProposal({ status: "idle" });
  };

  // ---- Keyboard -------------------------------------------------------------------

  const onBlockKeyDown = (index: number) => (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.target !== e.currentTarget) return; // inner controls keep their own keys
    const focusAt = (i: number) => {
      const s = steps[Math.max(0, Math.min(i, steps.length - 1))];
      if (s) blockRefs.current.get(s.id)?.focus();
    };
    if (e.altKey && (e.key === "ArrowUp" || e.key === "ArrowDown")) {
      e.preventDefault();
      move(index, e.key === "ArrowUp" ? -1 : 1);
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      focusAt(index - 1);
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      focusAt(index + 1);
    } else if (e.key === "Home") {
      e.preventDefault();
      focusAt(0);
    } else if (e.key === "End") {
      e.preventDefault();
      focusAt(steps.length - 1);
    } else if (e.key === "Delete" || e.key === "Backspace") {
      e.preventDefault();
      remove(index);
    } else if (e.key === "Insert" || e.key === "a" || e.key === "A") {
      e.preventDefault();
      searchRef.current?.focus();
      announce(t("fallbackBlocks.pickFirst"));
    } else if (e.key === "Escape" && drag) {
      setDrag(null);
    }
  };

  const onRootKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const el = e.target as HTMLElement;
    if (el instanceof HTMLInputElement && (el.type === "search" || el.type === "text")) return;
    if (!(e.ctrlKey || e.metaKey)) return;
    const k = e.key.toLowerCase();
    if (k === "z" && !e.shiftKey) {
      e.preventDefault();
      doUndo();
    } else if (k === "y" || (k === "z" && e.shiftKey)) {
      e.preventDefault();
      doRedo();
    }
  };

  // ---- Pointer drag ---------------------------------------------------------------

  const onHandleDown = (index: number) => (e: PointerEvent<HTMLElement>) => {
    const step = steps[index];
    if (!step || e.button !== 0) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    const midpoints = steps.map((s) => {
      const r = blockRefs.current.get(s.id)?.getBoundingClientRect();
      return r ? r.top + r.height / 2 : 0;
    });
    setFocused(index);
    setDrag({ id: step.id, from: index, to: index, startY: e.clientY, dy: 0, midpoints });
  };
  const onHandleMove = (e: PointerEvent<HTMLElement>) => {
    if (!drag) return;
    const raw = dropTarget(drag.midpoints, e.clientY, drag.from);
    // The end block stays last, so clamp the preview the same way moveStep will.
    const endAt = steps.findIndex(isEnd);
    const to = endAt >= 0 ? Math.min(raw, endAt - 1) : raw;
    setDrag({ ...drag, to, dy: e.clientY - drag.startY });
  };
  const onHandleUp = () => {
    if (!drag) return;
    const d = drag;
    setDrag(null);
    if (d.to === d.from) return;
    const step = steps[d.from];
    const next = moveStep(steps, d.from, d.to);
    if (!step || next === steps) return;
    const at = next.indexOf(step);
    setFocused(at);
    commit(next, t("fallbackBlocks.movedTo", { block: describeStep(step, models), n: at + 1, total: next.length }), step.id);
  };

  const dropMark = (index: number): "before" | "after" | null => {
    if (!drag || drag.to === drag.from || index !== drag.to) return null;
    return drag.to > drag.from ? "after" : "before";
  };

  // ---- Render -------------------------------------------------------------------

  const roleLabel = employee.role_label;
  const insertAt = insertionIndex(steps, focused);
  const insertHint = steps.length === 0 ? t("fallbackBlocks.insertStart") : focused != null && steps[focused] ? t("fallbackBlocks.insertBelow", { n: Math.min(insertAt, steps.length) }) : t("fallbackBlocks.insertAboveEnd");
  const reasonId = "fb-save-reason";

  return (
    <div className="fb-editor" onKeyDown={onRootKeyDown}>
      <div className="fb-toolbar" role="toolbar" aria-label={t("fallbackBlocks.toolbarLabel")}>
        <div className="fb-toolbar-left">
          <IconButton icon={Undo2} label={t("fallbackBlocks.undo")} onClick={doUndo} disabled={!canUndo(history)} />
          <IconButton icon={Redo2} label={t("fallbackBlocks.redo")} onClick={doRedo} disabled={!canRedo(history)} />
          <span className="fb-toolbar-sep" aria-hidden />
          <Button icon={Sparkles} onClick={() => void propose()} busy={proposal.status === "loading"}>
            {t("fallbackBlocks.autoSetUp")}
          </Button>
          {!hideApplyToCompany && (
            <Button icon={Building2} onClick={() => setConfirmCompany(true)} disabled={!readiness.ok || saving !== null} aria-describedby={readiness.ok ? undefined : reasonId}>
              {t("fallbackBlocks.applyCompany")}
            </Button>
          )}
        </div>
        <div className="fb-toolbar-right">
          <span id={reasonId} className={readiness.ok ? "fb-muted" : "fb-save-reason"}>
            {readiness.ok ? (dirty ? t("fallbackBlocks.unsaved") : t("fallbackBlocks.saved")) : readiness.reason}
          </span>
          <Button variant="primary" icon={Save} onClick={saveEmployee} disabled={!readiness.ok || !dirty} busy={saving === "employee"} aria-describedby={reasonId}>
            {t("fallbackBlocks.save")}
          </Button>
        </div>
      </div>
      {steps.length > 0 && (
        <p className="fb-keys">
          <span className="fb-keys-title">{t("fallbackBlocks.keyboardTitle")}</span>
          {KEYBOARD_HINTS.map((h) => (
            <span key={h.action} className="fb-key-hint">
              {h.keys.map((k) => (
                <Kbd key={k}>{k}</Kbd>
              ))}
              <span>{h.action}</span>
            </span>
          ))}
        </p>
      )}

      {proposal.status === "ready" && <ProposalPanel diff={proposal.diff} summary={proposal.summary} models={models} onAccept={acceptProposal} onReject={() => { setProposal({ status: "idle" }); announce(t("fallbackBlocks.proposalDiscarded")); }} />}

      {eligibilityError != null && <ErrorState compact error={eligibilityError} title={t("fallbackBlocks.eligibilityError")} />}

      {lastResult && lastResult.skipped.length > 0 && (
        <section className="fb-skipped" aria-label={t("fallbackBlocks.skippedLabel")}>
          <strong>{plural("fallbackBlocks.notAppliedTo", lastResult.skipped.length)}</strong>
          <ul>
            {lastResult.skipped.map((s) => (
              <li key={s.employee_name}>
                {s.employee_name}: {modelReason(s.reason)}
              </li>
            ))}
          </ul>
        </section>
      )}

      <div className="fb-layout">
        <div className="fb-canvas">
          <p className="fb-canvas-intro">
            {t("fallbackBlocks.canvasIntro", { name: employee.name, role: roleLabel })}
            {report?.minimum_tier && report.minimum_tier !== "unrated" ? t("fallbackBlocks.canvasMinimum", { role: roleLabel, tier: TIER_LABEL[report.minimum_tier] }) : ""}
          </p>
          {chainIssues.length > 0 && (
            <ul className="fb-chain-issues">
              {chainIssues.map((i) => (
                <IssueItem key={i.message} issue={i} />
              ))}
            </ul>
          )}
          {steps.length === 0 ? (
            <p className="fb-empty">{t("fallbackBlocks.emptyChain")}</p>
          ) : (
            <ol className="fb-chain" aria-label={t("fallbackBlocks.chainLabel", { name: employee.name, keys: keyboardHintText() })}>
              {steps.map((step, i) => {
                const endAt = steps.findIndex(isEnd);
                const lastMovable = (endAt < 0 ? steps.length : endAt) - 1;
                return (
                  <li key={step.id} className="fb-chain-item">
                    <ChainBlock
                      ref={(el) => {
                        if (el) blockRefs.current.set(step.id, el);
                        else blockRefs.current.delete(step.id);
                      }}
                      step={step}
                      index={i}
                      count={steps.length}
                      models={models}
                      roleLabel={roleLabel}
                      verdict={step.type === "try" ? report?.steps[step.id] : undefined}
                      issues={issues.filter((x) => x.stepId === step.id)}
                      tabbable={Math.min(focused ?? 0, steps.length - 1) === i}
                      dragging={drag?.id === step.id}
                      dragOffset={drag?.id === step.id ? drag.dy : 0}
                      dropMark={dropMark(i)}
                      canMoveUp={!isEnd(step) && i > 0}
                      canMoveDown={!isEnd(step) && i < lastMovable}
                      onFocus={() => setFocused(i)}
                      onKeyDown={onBlockKeyDown(i)}
                      onHandlePointerDown={onHandleDown(i)}
                      onHandlePointerMove={onHandleMove}
                      onHandlePointerUp={onHandleUp}
                      onHandlePointerCancel={() => setDrag(null)}
                      onMove={(delta) => move(i, delta)}
                      onRemove={() => remove(i)}
                      onChange={change}
                    />
                  </li>
                );
              })}
            </ol>
          )}
          {steps.some((s) => s.type === "try") && <ConditionsHelp />}
        </div>
        <Palette
          models={models}
          search={search}
          onSearch={setSearch}
          minimumTier={report?.minimum_tier ?? null}
          roleLabel={roleLabel}
          insertHint={insertHint}
          searchRef={searchRef}
          onAddModel={(option) => insert(tryFromOption(option, false))}
          onAddWait={() => insert({ id: makeId(), type: "wait", seconds: DEFAULT_WAIT_SECONDS })}
          onAddEnd={(type) => insert({ id: makeId(), type })}
        />
      </div>

      <ConfirmDialog
        open={confirmCompany}
        onClose={() => setConfirmCompany(false)}
        onConfirm={() => void save("company")}
        title={t("fallbackBlocks.confirmTitle")}
        confirmLabel={t("fallbackBlocks.confirmLabel")}
        busy={saving === "company"}
      >
        <p>{t("fallbackBlocks.confirmBody1", { name: employee.name })}</p>
        <p>{t("fallbackBlocks.confirmBody2")}</p>
      </ConfirmDialog>
      <ConfirmDialog
        open={confirmWarned}
        onClose={() => setConfirmWarned(false)}
        onConfirm={() => void save("employee", true)}
        title={t("ownerChoice.keepTitle")}
        confirmLabel={t("ownerChoice.keepConfirm")}
        busy={saving === "employee"}
      >
        <p>{t("ownerChoice.keepBody", { name: employee.name })}</p>
        <ul>
          {warned.map((w) => (
            <li key={w.id}>{t("ownerChoice.warningLine", { name: w.name, warning: w.warning })}</li>
          ))}
        </ul>
      </ConfirmDialog>
    </div>
  );
}
