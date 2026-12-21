/**
 * "Get a free key": walks an owner who has a vendor account but no API key
 * through making one, for vendors whose keys cost nothing to create.
 *
 * 1. Choose a vendor (only those in data.ts, each from a sourced doc).
 * 2. Open the vendor's own key page in the browser, and read the free-tier
 *    limits and data use, shown as "may change" with source and date.
 * 3. Paste the key. It goes to `adapter.onKeyReady`, which hands it to the
 *    Agents tab's add-account flow.
 *
 * The key is typed into an uncontrolled password field, as in
 * provider-dashboard's AccountDialog: read once at submit, the field cleared
 * at the same moment, never put in React state, never logged, never shown.
 */
import { ArrowLeft, Check, ExternalLink, Gift, KeyRound } from "lucide-react";
import { useId, useReducer, useRef, useState, type FormEvent } from "react";
import { Badge, Button, cx } from "@/components/ui";
import { FREE_KEY_PROVIDERS } from "./data";
import { useT } from "@/lib/i18n";
import { INITIAL_STATE, canAdvance, checkedText, cleanKey, findProvider, guideReducer, isOpenableUrl, keyProblem, mayChange, stepLabel, stepNumber, vendorSteps, vendorText } from "./logic";
import type { FreeKeyGuideAdapter, FreeKeyProvider, GuideState, ProviderKind } from "./types";
import "./free-key-guide.css";

export interface FreeKeyGuideProps {
  adapter: FreeKeyGuideAdapter;
  /** Vendors to offer. Defaults to the sourced list in data.ts. */
  providers?: readonly FreeKeyProvider[];
  /** Start with this vendor chosen (e.g. from a provider card's "Get a free key"). */
  initialProvider?: ProviderKind;
  /** Called from "Close" on the last step, and from "Cancel". Hidden when absent. */
  onClose?: () => void;
  /** Leave out the title, for a dialog that already shows it. */
  bare?: boolean;
  /** Rendering tests: the state to start in. */
  initialState?: GuideState;
}

const errorText = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function FreeKeyGuide({ adapter, providers = FREE_KEY_PROVIDERS, initialProvider, onClose, bare = false, initialState }: FreeKeyGuideProps) {
  const t = useT();
  const id = useId();
  const [state, dispatch] = useReducer(guideReducer, initialState ?? (findProvider(providers, initialProvider ?? null) ? { ...INITIAL_STATE, provider: initialProvider ?? null } : INITIAL_STATE));
  const provider = findProvider(providers, state.provider);
  const keyRef = useRef<HTMLInputElement>(null);
  /** Whether the key field has text. The key itself is not kept. */
  const [keyEntered, setKeyEntered] = useState(false);
  const [keyError, setKeyError] = useState<string | null>(null);
  const [failure, setFailure] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const n = stepNumber(state.step);

  const open = async (url: string) => {
    if (!isOpenableUrl(url)) return;
    setFailure(null);
    try {
      await adapter.openExternal(url);
      dispatch({ type: "opened" });
    } catch (err) {
      setFailure(t("freeKeyGuide.openFailed", { error: errorText(err) }));
    }
  };

  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (!provider) return;
    // Read the key once and clear the field before anything else happens.
    const field = keyRef.current;
    const raw = field?.value ?? "";
    const problem = keyProblem(raw);
    if (problem) {
      setKeyError(problem);
      return;
    }
    if (field) field.value = "";
    setKeyEntered(false);
    setKeyError(null);
    setFailure(null);
    setBusy(true);
    try {
      await adapter.onKeyReady(provider.kind, cleanKey(raw));
      dispatch({ type: "saved" });
    } catch (err) {
      setFailure(t("freeKeyGuide.addFailed", { error: errorText(err) }));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="fk" aria-labelledby={bare ? undefined : `${id}-title`} aria-label={bare ? t("freeKeyGuide.title") : undefined}>
      <header className="fk-head">
        {!bare && (
          <h2 className="fk-title" id={`${id}-title`}>
            <Gift size={16} aria-hidden /> {t("freeKeyGuide.title")}
          </h2>
        )}
        {n != null && (
          <p className="fk-step-count" aria-live="polite">
            {t("freeKeyGuide.stepOf", { n, total: 3, label: stepLabel(state.step) })}
          </p>
        )}
      </header>

      {state.step === "choose" && (
        <div className="fk-body">
          <p className="fk-lead">{t("freeKeyGuide.chooseLead")}</p>
          {providers.length === 0 ? (
            <p className="fk-faint">{t("freeKeyGuide.noVendors")}</p>
          ) : (
            <fieldset className="fk-choices">
              <legend className="field-label">{t("freeKeyGuide.vendor")}</legend>
              {providers.map((p) => (
                <label key={p.kind} className={cx("fk-choice", state.provider === p.kind && "is-selected")}>
                  <input type="radio" name={`${id}-provider`} value={p.kind} checked={state.provider === p.kind} onChange={() => dispatch({ type: "choose", provider: p.kind })} />
                  <span className="fk-choice-text">
                    <span className="fk-choice-name">{p.name}</span>
                    <span className="fk-faint">{vendorText(p, "free_tier")}</span>
                  </span>
                </label>
              ))}
            </fieldset>
          )}
        </div>
      )}

      {state.step === "create" && provider && (
        <div className="fk-body">
          <p className="fk-lead">{t("freeKeyGuide.createLead", { name: provider.name })}</p>
          <ol className="fk-steps">
            {vendorSteps(provider).map((s) => (
              <li key={s}>{s}</li>
            ))}
          </ol>
          <div className="fk-open">
            <Button variant="primary" icon={ExternalLink} onClick={() => void open(provider.create_key_url)}>
              {t("freeKeyGuide.open", { name: provider.name })}
            </Button>
            <code className="fk-url selectable">{provider.create_key_url}</code>
          </div>

          <dl className="fk-facts">
            <dt>
              {t("freeKeyGuide.freeTier")} <Badge tone="warn">{mayChange()}</Badge>
            </dt>
            <dd>{vendorText(provider, "free_tier")}</dd>
            <dt>{t("freeKeyGuide.yourData")}</dt>
            <dd>{vendorText(provider, "data_use")}</dd>
            {provider.caveat && (
              <>
                <dt>{t("freeKeyGuide.goodToKnow")}</dt>
                <dd>{vendorText(provider, "caveat")}</dd>
              </>
            )}
            <dt>{t("freeKeyGuide.source")}</dt>
            <dd>
              <button type="button" className="link-btn" onClick={() => void open(provider.source_url)}>
                {provider.source_url}
              </button>
              <span className="fk-faint"> {checkedText(provider)}</span>
            </dd>
          </dl>

          <label className="fk-check">
            <input type="checkbox" checked={state.acknowledged} onChange={(e) => dispatch({ type: "acknowledge", value: e.target.checked })} />
            <span>{t("freeKeyGuide.acknowledge")}</span>
          </label>
        </div>
      )}

      {state.step === "paste" && provider && (
        <form id={`${id}-form`} className="fk-body" onSubmit={(e) => void submit(e)} noValidate autoComplete="off">
          <p className="fk-lead">{t("freeKeyGuide.pasteLead", { name: provider.name })}</p>
          <div className="field">
            <label className="field-label" htmlFor={`${id}-key`}>
              {t("freeKeyGuide.keyLabel", { name: provider.name })}
            </label>
            <input
              ref={keyRef}
              id={`${id}-key`}
              className="input mono"
              type="password"
              autoComplete="off"
              spellCheck={false}
              aria-invalid={keyError ? true : undefined}
              aria-describedby={`${id}-key-hint ${id}-key-error`}
              onChange={(e) => {
                const has = e.target.value.length > 0;
                if (has !== keyEntered) setKeyEntered(has);
                if (keyError) setKeyError(null);
              }}
            />
            <p className="field-hint" id={`${id}-key-hint`}>
              {t("freeKeyGuide.keyHint")}
            </p>
            <p className="field-error" id={`${id}-key-error`} aria-live="polite">
              {keyError ?? ""}
            </p>
          </div>
        </form>
      )}

      {state.step === "done" && provider && (
        <div className="fk-body">
          <p className="fk-done" role="status">
            <Check size={16} aria-hidden /> {t("freeKeyGuide.connected", { name: provider.name })}
          </p>
          <p className="fk-faint">{t("freeKeyGuide.doneHint", { name: provider.name })}</p>
        </div>
      )}

      {failure && (
        <p className="field-error fk-failure" role="alert">
          {failure}
        </p>
      )}

      <footer className="fk-foot">
        {(state.step === "create" || state.step === "paste") && (
          <Button variant="ghost" icon={ArrowLeft} onClick={() => dispatch({ type: "back" })} disabled={busy}>
            {t("freeKeyGuide.back")}
          </Button>
        )}
        <span className="fk-spacer" />
        {onClose && state.step !== "done" && (
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {t("common.cancel")}
          </Button>
        )}
        {(state.step === "choose" || state.step === "create") && (
          <Button variant="primary" onClick={() => dispatch({ type: "next" })} why={!canAdvance(state) && t("whyOff.missing")}>
            {t("freeKeyGuide.next")}
          </Button>
        )}
        {state.step === "paste" && (
          <Button variant="primary" type="submit" form={`${id}-form`} icon={KeyRound} busy={busy} why={!keyEntered && t("whyOff.missing")}>
            {t("freeKeyGuide.addKey")}
          </Button>
        )}
        {state.step === "done" && onClose && (
          <Button variant="primary" onClick={onClose}>
            {t("common.close")}
          </Button>
        )}
      </footer>
    </section>
  );
}
