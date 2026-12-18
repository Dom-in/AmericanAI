import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, Field, Segmented, Switch } from "@/components/ui";
import { api, type Capabilities, type ModelEntry, type ModelOverrides, type Support } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { PRICING_SOURCE_LABEL, formatBytes, formatDateTime } from "@/lib/format";
import { formatNumber, t as translate, useT } from "@/lib/i18n";
import { CAPABILITIES, SUPPORT_LABEL, parseOptionalNumber, parseStrengths } from "@/lib/models";
import { rich } from "@/features/workspace/rich";
import { toast } from "@/lib/toast";

const EMPTY: ModelOverrides = { display_name: null, context_window: null, capabilities: null, pricing: null, disabled: false, strengths: [], tier: null };

// Labels are getters, so they follow the current language.
const SUPPORT_OPTIONS: readonly { value: Support; readonly label: string }[] = (["yes", "no", "unknown"] as const).map((value) => ({
  value,
  get label() {
    return SUPPORT_LABEL[value];
  },
}));

const TIER_OPTIONS = [
  {
    value: "",
    get label() {
      return translate("models.unrated");
    },
  },
  { value: "1", label: "1" },
  { value: "2", label: "2" },
  { value: "3", label: "3" },
  { value: "4", label: "4" },
  { value: "5", label: "5" },
] as const;
type TierValue = (typeof TIER_OPTIONS)[number]["value"];

/**
 * Corrections layered over what the provider reported. The registry shows the
 * effective value; an override is stored only for fields the user changes here.
 */
export function OverrideDialog({ model, onClose }: { model: ModelEntry; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const o = model.overrides;
  const [displayName, setDisplayName] = useState(o.display_name ?? "");
  const [context, setContext] = useState(o.context_window != null ? String(o.context_window) : "");
  const [priceIn, setPriceIn] = useState(o.pricing ? String(o.pricing.input_per_mtok) : "");
  const [priceOut, setPriceOut] = useState(o.pricing ? String(o.pricing.output_per_mtok) : "");
  const [overrideCaps, setOverrideCaps] = useState(o.capabilities != null);
  const [caps, setCaps] = useState<Capabilities>(o.capabilities ?? model.info.capabilities);
  const [tier, setTier] = useState<TierValue>(o.tier != null && o.tier >= 1 && o.tier <= 5 ? (String(o.tier) as TierValue) : "");
  const [strengths, setStrengths] = useState(o.strengths.join(", "));
  const [disabled, setDisabled] = useState(o.disabled);
  const [submitted, setSubmitted] = useState(false);

  const ctx = parseOptionalNumber(context);
  const pin = parseOptionalNumber(priceIn);
  const pout = parseOptionalNumber(priceOut);
  const errors = {
    context: ctx === "invalid" || (typeof ctx === "number" && !Number.isInteger(ctx)) ? t("models.ctxError") : null,
    price: pin === "invalid" || pout === "invalid" ? t("models.priceInvalid") : (pin === null) !== (pout === null) ? t("models.priceBoth") : null,
  };
  const valid = !errors.context && !errors.price;

  const save = useMutation({
    mutationFn: (next: ModelOverrides) => api.modelSetOverrides(model.account_id, model.info.model_id, next),
    onSuccess: async () => {
      // Overrides emit no backend event, so refresh the registry here.
      await client.invalidateQueries({ queryKey: queryKeys.models });
      toast("success", t("models.saved"));
      onClose();
    },
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (!valid) return;
    save.mutate({
      display_name: displayName.trim() || null,
      context_window: typeof ctx === "number" ? ctx : null,
      capabilities: overrideCaps ? caps : null,
      pricing: typeof pin === "number" && typeof pout === "number" ? { input_per_mtok: pin, output_per_mtok: pout, source: "user" } : null,
      disabled,
      strengths: parseStrengths(strengths),
      tier: tier ? Number(tier) : null,
    });
  };

  const reported = model.info.pricing && model.info.pricing.source !== "user" ? model.info.pricing : null;
  const hasOverrides = JSON.stringify(o) !== JSON.stringify(EMPTY);
  const formId = "override-form";

  return (
    <Dialog
      open
      onClose={onClose}
      size="lg"
      title={model.info.display_name}
      description={
        <span className="selectable">
          {rich(t("models.onAccount", { account: model.account_name, provider: model.provider_name }), { model: <span className="mono">{model.info.model_id}</span> })}
        </span>
      }
      footer={
        <>
          <span className="dialog-foot-spread">
            <Button variant="ghost" disabled={!hasOverrides || save.isPending} onClick={() => save.mutate(EMPTY)} title={t("models.resetTitle")}>
              {t("models.reset")}
            </Button>
          </span>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form={formId} busy={save.isPending}>
            {t("common.save")}
          </Button>
        </>
      }
    >
      <form id={formId} className="form" onSubmit={submit} noValidate>
        <dl className="dl override-facts">
          <dt>{t("models.discovered")}</dt>
          <dd>{formatDateTime(model.discovered_at)}</dd>
          <dt>{t("models.lastVerifiedBy")}</dt>
          <dd>{model.last_verified_at ? formatDateTime(model.last_verified_at) : t("models.neverUsedCap")}</dd>
          {model.info.max_output_tokens != null && (
            <>
              <dt>{t("models.maxOutput")}</dt>
              <dd className="num">{t("models.tokens", { count: model.info.max_output_tokens, n: formatNumber(model.info.max_output_tokens) })}</dd>
            </>
          )}
          {model.info.size_bytes != null && (
            <>
              <dt>{t("models.sizeOnDisk")}</dt>
              <dd className="num">{formatBytes(model.info.size_bytes)}</dd>
            </>
          )}
        </dl>

        <div className="form-row">
          <Field label={t("models.displayName")} optional hint={t("models.displayNameHint")}>
            {(p) => <input className="input" value={displayName} onChange={(e) => setDisplayName(e.target.value)} placeholder={model.info.model_id} {...p} />}
          </Field>
          <Field label={t("models.contextLabel")} optional error={submitted ? errors.context : null} hint={o.context_window == null && model.info.context_window != null ? t("models.providerReports", { n: formatNumber(model.info.context_window) }) : t("models.setWhenNot")}>
            {(p) => <input className="input num" inputMode="numeric" value={context} onChange={(e) => setContext(e.target.value)} placeholder={model.info.context_window != null ? String(model.info.context_window) : t("common.unknown")} {...p} />}
          </Field>
        </div>

        <fieldset className="fieldset">
          <legend>{t("models.pricingLegend")}</legend>
          <div className="form-row">
            <Field label={t("models.input")} optional>
              {(p) => <input className="input num" inputMode="decimal" value={priceIn} onChange={(e) => setPriceIn(e.target.value)} placeholder={reported ? String(reported.input_per_mtok) : t("common.unknown")} {...p} />}
            </Field>
            <Field label={t("models.output")} optional error={submitted ? errors.price : null}>
              {(p) => <input className="input num" inputMode="decimal" value={priceOut} onChange={(e) => setPriceOut(e.target.value)} placeholder={reported ? String(reported.output_per_mtok) : t("common.unknown")} {...p} />}
            </Field>
          </div>
          <p className="field-hint">
            {reported
              ? t("models.withoutOwn", { source: PRICING_SOURCE_LABEL[reported.source] })
              : t("models.noPricing")}{" "}
            {t("models.applyAfter")}
          </p>
        </fieldset>

        <fieldset className="fieldset">
          <legend>{t("models.capabilities")}</legend>
          <Switch checked={overrideCaps} onChange={setOverrideCaps} label={t("models.correctCaps")} />
          <div className="cap-grid" aria-disabled={!overrideCaps}>
            {CAPABILITIES.map((c) => (
              <div className="cap-grid-row" key={c.key}>
                <span>{c.label}</span>
                {overrideCaps ? (
                  <Segmented label={c.label} value={caps[c.key]} options={SUPPORT_OPTIONS} onChange={(v) => setCaps((prev) => ({ ...prev, [c.key]: v }))} />
                ) : (
                  <span className="muted">{SUPPORT_OPTIONS.find((s) => s.value === model.info.capabilities[c.key])?.label}</span>
                )}
              </div>
            ))}
          </div>
        </fieldset>

        <div className="form-row">
          <Field label={t("models.tier")} optional hint={t("models.tierHint")}>
            {() => <Segmented label={t("models.tier")} value={tier} options={TIER_OPTIONS} onChange={setTier} />}
          </Field>
          <Field label={t("models.strengthsLabel")} optional hint={t("models.strengthsHint")}>
            {(p) => <input className="input" value={strengths} onChange={(e) => setStrengths(e.target.value)} {...p} />}
          </Field>
        </div>

        <Switch checked={disabled} onChange={setDisabled} label={t("models.disable")} />

        {save.error && (
          <p className="field-error selectable" role="alert">
            {save.error.message}
          </p>
        )}
      </form>
    </Dialog>
  );
}
