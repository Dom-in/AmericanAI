/**
 * First-run setup: 1 Language, 2 Connect your AI, 3 Your first company,
 * 4 Optional extras, 5 Done. Talks to the app only through `adapter`.
 *
 * Keyboard and screen readers: each step change moves focus to the step heading
 * and is announced; the language list is one Tab stop with arrow keys (roving);
 * the embedded free-key guide returns focus to its opener when closed.
 */
import { ArrowLeft, ArrowRight, Building2, Check, Cpu, ExternalLink, Gift, KeyRound, LogIn, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useId, useReducer, useRef, useState } from "react";
import { Badge, Button, Field, Status, StatusDot, cx, type Tone } from "@/components/ui";
import { announce } from "@/lib/announce";
import { captureFocus, focusProgrammatically } from "@/lib/focusReturn";
import { useRoving } from "@/lib/roving";
import { FreeKeyGuide } from "../free-key-guide/FreeKeyGuide";
import { EMPTY_CONNECTIONS, advanceProblem, canAdvance, connectedCount, connectedLocal, connectedSignIn, errorText, initialState as makeInitial, isOpenableUrl, pickLocale, reducer, result, stepNumber, summaryRows } from "./logic";
import { DEFAULT_LOCALES, LOCAL_NAMES, S, SIGN_IN_VENDORS } from "./strings";
import { STEPS, type Connections, type FirstRunAdapter, type FirstRunState, type LocalRuntime, type SignInStatus } from "./types";
import "./first-run.css";

export interface FirstRunProps {
  adapter: FirstRunAdapter;
  /** Rendering tests: the state to start in. */
  initialState?: FirstRunState;
  /** Rendering tests: connections to show before `getConnections` answers. */
  initialConnections?: Connections;
}

const LOCAL_RUNTIMES: readonly LocalRuntime[] = ["ollama", "lm_studio"];

export function FirstRun({ adapter, initialState, initialConnections }: FirstRunProps) {
  const locales = adapter.locales?.length ? adapter.locales : DEFAULT_LOCALES;
  const [state, dispatch] = useReducer(reducer, initialState ?? makeInitial(pickLocale(locales, adapter.currentLocale)));
  const [conn, setConn] = useState<Connections>(initialConnections ?? EMPTY_CONNECTIONS);
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const firstRender = useRef(true);
  const id = useId();
  const n = stepNumber(state.step);
  const stepText = S.stepOf(n, STEPS.length, S.stepLabel[state.step]);

  // Focus the heading and announce on every step change (not on first mount).
  useEffect(() => {
    if (firstRender.current) {
      firstRender.current = false;
      return;
    }
    setError(null);
    if (headingRef.current) focusProgrammatically(headingRef.current);
    announce(stepText);
  }, [state.step]);

  const refresh = useCallback(async () => {
    setChecking(true);
    try {
      const c = await adapter.getConnections();
      setConn(c);
      setError(null);
      announce(S.connectedCount(connectedCount(c)));
    } catch (e) {
      setError(S.connectFailed(errorText(e)));
    } finally {
      setChecking(false);
    }
  }, [adapter]);

  useEffect(() => {
    if (state.step === "connect") void refresh();
  }, [state.step, refresh]);

  /** Runs an adapter call, shows its error, and returns whether it succeeded. */
  const run = async (fn: () => unknown, fail: (msg: string) => string): Promise<boolean> => {
    setBusy(true);
    setError(null);
    try {
      await fn();
      return true;
    } catch (e) {
      setError(fail(errorText(e)));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const open = (url: string) => {
    if (isOpenableUrl(url)) void run(() => adapter.openExternal(url), (m) => m);
  };

  const next = async () => {
    if (state.step === "extras" && !(await run(() => adapter.saveExtras(state.extras), S.extrasFailed))) return;
    dispatch({ type: "next" });
  };

  const problem = advanceProblem(state, conn);
  const problemId = `${id}-problem`;

  return (
    <section className="fr" aria-labelledby={`${id}-heading`}>
      <header className="fr-head">
        <p className="fr-kicker">{S.title}</p>
        <h2 className="fr-title" id={`${id}-heading`} ref={headingRef}>
          {S.stepLabel[state.step]}
        </h2>
        <p className="fr-count">{S.stepOf(n, STEPS.length, S.stepLabel[state.step])}</p>
        <ol className="fr-progress" aria-hidden>
          {STEPS.map((s, i) => (
            <li key={s} className={cx("fr-progress-item", i < n - 1 && "is-done", i === n - 1 && "is-current")} />
          ))}
        </ol>
      </header>

      <div className="fr-body">
        {state.step === "language" && (
          <LanguageStep
            locales={locales}
            value={state.locale}
            onChange={(code) => {
              dispatch({ type: "locale", code });
              void run(() => adapter.onLocale(code), S.languageFailed);
            }}
          />
        )}
        {state.step === "connect" && (
          <ConnectStep adapter={adapter} conn={conn} checking={checking} busy={busy} skipAi={state.skipAi} onSkipAi={(value) => dispatch({ type: "skipAi", value })} onRefresh={refresh} onOpen={open} run={run} />
        )}
        {state.step === "company" && (
          <div className="fr-stack">
            <p className="fr-intro">{S.companyIntro}</p>
            <div className="fr-actions-row">
              <Button
                variant={state.company === "wizard" ? "primary" : "secondary"}
                icon={Building2}
                busy={busy}
                aria-pressed={state.company === "wizard"}
                onClick={async () => {
                  if (await run(() => adapter.startCompanyWizard(), S.companyFailed)) {
                    dispatch({ type: "company", value: "wizard" });
                    announce(S.companyStarted);
                  }
                }}
              >
                {S.companyWizard}
              </Button>
              <Button variant="ghost" aria-pressed={state.company === "skipped"} onClick={() => dispatch({ type: "company", value: "skipped" })}>
                {S.companySkip}
              </Button>
            </div>
            {state.company === "wizard" && <Status tone="ok">{S.companyStarted}</Status>}
            {state.company === "skipped" && <p className="fr-note">{S.companySkipNote}</p>}
          </div>
        )}
        {state.step === "extras" && (
          <div className="fr-stack">
            <p className="fr-intro">{S.extrasIntro}</p>
            <div className="fr-extra">
              <h3 className="fr-card-title">{S.discordTitle}</h3>
              <SwitchField label={S.discordSwitch} hint={S.discordHint} checked={state.extras.discordPresence} onChange={(v) => dispatch({ type: "extras", patch: { discordPresence: v } })} />
            </div>
            <div className="fr-extra">
              <h3 className="fr-card-title">{S.telegramTitle}</h3>
              <p className="fr-note">{S.telegramBody}</p>
            </div>
            <div className="fr-extra">
              <h3 className="fr-card-title">{S.updatesTitle}</h3>
              <SwitchField label={S.updatesSwitch} hint={S.updatesHint} checked={state.extras.autoCheckUpdates} onChange={(v) => dispatch({ type: "extras", patch: { autoCheckUpdates: v } })} />
            </div>
          </div>
        )}
        {state.step === "done" && (
          <div className="fr-stack">
            <p className="fr-intro">{S.doneIntro}</p>
            <dl className="fr-summary">
              {summaryRows(result(state, conn), locales).map(([k, v]) => (
                <div key={k} className="fr-summary-row">
                  <dt>{k}</dt>
                  <dd>{v}</dd>
                </div>
              ))}
            </dl>
          </div>
        )}
      </div>

      <p className="fr-error" role="alert">
        {error ?? ""}
      </p>

      <footer className="fr-foot">
        {problem && (
          <p className="fr-problem" id={problemId}>
            {problem}
          </p>
        )}
        <div className="fr-foot-buttons">
          {n > 1 && state.step !== "done" && (
            <Button variant="ghost" icon={ArrowLeft} onClick={() => dispatch({ type: "back" })} disabled={busy}>
              {S.back}
            </Button>
          )}
          {state.step === "done" ? (
            <Button variant="primary" icon={Check} onClick={() => adapter.finish(result(state, conn))}>
              {S.finish}
            </Button>
          ) : (
            <Button variant="primary" icon={ArrowRight} onClick={next} disabled={!canAdvance(state, conn) || busy} aria-describedby={problem ? problemId : undefined}>
              {S.next}
            </Button>
          )}
        </div>
      </footer>
    </section>
  );
}

function LanguageStep({ locales, value, onChange }: { locales: readonly { code: string; nativeName: string; englishName?: string }[]; value: string; onChange: (code: string) => void }) {
  const item = useRoving({
    count: locales.length,
    selectedIndex: locales.findIndex((l) => l.code === value),
    onMove: (i) => {
      const l = locales[i];
      if (l) onChange(l.code);
    },
    orientation: "vertical",
  });
  return (
    <div className="fr-stack">
      <p className="fr-intro">{S.languageIntro}</p>
      <div className="fr-langs" role="radiogroup" aria-label={S.languageGroup}>
        {locales.map((l, i) => {
          const selected = l.code === value;
          return (
            <button key={l.code} type="button" role="radio" aria-checked={selected} lang={l.code} className={cx("fr-lang", selected && "is-selected")} onClick={() => onChange(l.code)} {...item(i)}>
              <span className="fr-lang-name">{l.nativeName}</span>
              {l.englishName && l.englishName !== l.nativeName && (
                <span className="fr-lang-en" lang="en">
                  {l.englishName}
                </span>
              )}
              {selected && <Check size={14} aria-hidden className="fr-lang-check" />}
            </button>
          );
        })}
      </div>
    </div>
  );
}

interface ConnectProps {
  adapter: FirstRunAdapter;
  conn: Connections;
  checking: boolean;
  busy: boolean;
  skipAi: boolean;
  onSkipAi: (v: boolean) => void;
  onRefresh: () => Promise<void>;
  onOpen: (url: string) => void;
  run: (fn: () => unknown, fail: (msg: string) => string) => Promise<boolean>;
}

const installTone: Record<SignInStatus["install"], Tone> = { installed: "ok", missing: "warn", unknown: "neutral" };

function ConnectStep({ adapter, conn, checking, busy, skipAi, onSkipAi, onRefresh, onOpen, run }: ConnectProps) {
  const [guideOpen, setGuideOpen] = useState(false);
  const restoreFocus = useRef<(() => void) | null>(null);
  const skipId = useId();
  const total = connectedCount(conn);
  const signedIn = connectedSignIn(conn);
  const local = connectedLocal(conn);

  const openGuide = () => {
    restoreFocus.current = captureFocus();
    setGuideOpen(true);
  };
  const closeGuide = () => {
    setGuideOpen(false);
    void onRefresh();
    // After React removes the guide, so focus lands on the still-present link.
    queueMicrotask(() => restoreFocus.current?.());
  };

  return (
    <div className="fr-stack">
      <p className="fr-intro">{S.connectIntro}</p>
      <div className="fr-status-line">
        <Status tone={total > 0 ? "ok" : "neutral"}>{S.connectedCount(total)}</Status>
        <Button variant="ghost" size="sm" icon={RefreshCw} busy={checking} onClick={() => void onRefresh()}>
          {checking ? S.checking : S.checkAgain}
        </Button>
      </div>

      <div className="fr-cards">
        <section className="fr-card" aria-labelledby={`${skipId}-key`}>
          <h3 className="fr-card-title" id={`${skipId}-key`}>
            <KeyRound size={16} aria-hidden />
            {S.apiKeyTitle}
            <StatusDot tone={conn.apiKeys > 0 ? "ok" : "neutral"} label={S.apiKeyCount(conn.apiKeys)} />
          </h3>
          <p className="fr-card-body">{S.apiKeyBody}</p>
          <p className="fr-card-state">{S.apiKeyCount(conn.apiKeys)}</p>
          <div className="fr-card-actions">
            <Button
              size="sm"
              disabled={busy}
              onClick={async () => {
                if (await run(() => adapter.addApiKey(), (m) => m)) void onRefresh();
              }}
            >
              {S.apiKeyAdd}
            </Button>
            <Button size="sm" variant="ghost" icon={Gift} aria-expanded={guideOpen} onClick={guideOpen ? closeGuide : openGuide}>
              {S.freeKeyLink}
            </Button>
          </div>
          <p className="fr-note">{S.freeKeyHint}</p>
        </section>

        <section className="fr-card" aria-labelledby={`${skipId}-signin`}>
          <h3 className="fr-card-title" id={`${skipId}-signin`}>
            <LogIn size={16} aria-hidden />
            {S.signInTitle}
            <StatusDot tone={signedIn.length ? "ok" : "neutral"} label={signedIn.length ? S.signedIn : S.notSignedIn} />
          </h3>
          <p className="fr-card-body">{S.signInBody}</p>
          <ul className="fr-vendors">
            {SIGN_IN_VENDORS.map((v) => {
              const s = conn.signIn.find((x) => x.vendor === v.vendor) ?? { vendor: v.vendor, install: "unknown" as const, signedIn: null };
              return (
                <li key={v.vendor} className="fr-vendor">
                  <div className="fr-vendor-head">
                    <span className="fr-vendor-name">{v.name}</span>
                    <Badge tone="neutral">{S.needsApp}</Badge>
                  </div>
                  <p className="fr-note">{v.plan}</p>
                  <div className="fr-vendor-state">
                    <Status tone={installTone[s.install]}>{S.installState[s.install]}</Status>
                    {s.install === "installed" && <Status tone={s.signedIn ? "ok" : "neutral"}>{s.signedIn === true ? S.signedIn : s.signedIn === false ? S.notSignedIn : S.signInUnknown}</Status>}
                  </div>
                  <div className="fr-card-actions">
                    {s.install !== "installed" && (
                      <Button size="sm" variant="ghost" icon={ExternalLink} onClick={() => onOpen(v.installUrl)}>
                        {S.getApp(v.name)}
                      </Button>
                    )}
                    {s.install === "installed" && s.signedIn !== true && adapter.openVendorSignIn && (
                      <Button
                        size="sm"
                        disabled={busy}
                        onClick={async () => {
                          if (await run(() => adapter.openVendorSignIn!(v.vendor), (m) => m)) void onRefresh();
                        }}
                      >
                        {S.openSignIn(v.name)}
                      </Button>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        </section>

        <section className="fr-card" aria-labelledby={`${skipId}-local`}>
          <h3 className="fr-card-title" id={`${skipId}-local`}>
            <Cpu size={16} aria-hidden />
            {S.localTitle}
            <StatusDot tone={local.length ? "ok" : "neutral"} label={local.length ? local.map((l) => LOCAL_NAMES[l]).join(", ") : S.localMissing} />
          </h3>
          <p className="fr-card-body">{S.localBody}</p>
          <ul className="fr-vendors">
            {LOCAL_RUNTIMES.map((rt) => {
              const l = conn.local.find((x) => x.runtime === rt);
              const tone: Tone = !l?.running ? "neutral" : l.models > 0 ? "ok" : "warn";
              const text = !l?.running ? S.localMissing : l.models > 0 ? S.localRunning(l.models) : S.localRunningNoModels;
              return (
                <li key={rt} className="fr-vendor fr-vendor-inline">
                  <span className="fr-vendor-name">{LOCAL_NAMES[rt]}</span>
                  <Status tone={tone}>{text}</Status>
                </li>
              );
            })}
          </ul>
        </section>
      </div>

      {guideOpen && (
        <div className="fr-guide">
          <FreeKeyGuide
            onClose={closeGuide}
            adapter={{
              openExternal: (url) => adapter.openExternal(url),
              onKeyReady: async (kind, key) => {
                await adapter.saveApiKey(kind, key);
                void onRefresh();
              },
            }}
          />
        </div>
      )}

      {total === 0 && (
        <div className="fr-skip">
          <label className="fr-check" htmlFor={skipId}>
            <input id={skipId} type="checkbox" checked={skipAi} onChange={(e) => onSkipAi(e.target.checked)} aria-describedby={`${skipId}-note`} />
            {S.skipAi}
          </label>
          <p className="fr-note" id={`${skipId}-note`}>
            {S.skipAiNote}
          </p>
        </div>
      )}
    </div>
  );
}

/** A switch with a visible label and hint, wired through the shared Field. */
function SwitchField({ label, hint, checked, onChange }: { label: string; hint: string; checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <Field label={label} hint={hint}>
      {({ id, "aria-describedby": describedBy }) => (
        <button id={id} type="button" role="switch" aria-checked={checked} aria-describedby={describedBy} className="switch fr-switch" onClick={() => onChange(!checked)}>
          <span className="switch-track" aria-hidden>
            <span className="switch-thumb" />
          </span>
          <span>{checked ? S.on : S.off}</span>
        </button>
      )}
    </Field>
  );
}

