import { Bot, Plus, RefreshCw, Search } from "lucide-react";
import { useMemo, useState } from "react";
import { useAppActions } from "@/app/actions";
import { GapRow } from "@/components/GapRow";
import { Disclosure } from "@/components/Disclosure";
import { Badge, Button, EmptyState, ErrorState, Page, Skeleton, Status, Switch } from "@/components/ui";
import { PAIRED_DEVICE, type Capabilities, type CapabilityKey, type ModelEntry, type ProviderKind } from "@/lib/api";
import { PRICING_SOURCE_LABEL, formatPricing } from "@/lib/format";
import { t as translate, useT } from "@/lib/i18n";
import { CAPABILITIES, DEFAULT_MODEL_FILTER, filterModels, modelKey, type ModelFilter } from "@/lib/models";
import { useAccounts, useModels } from "@/lib/queries";
import { useWindowedList } from "@/lib/useWindowedList";
import { ManualModelDialog } from "./ManualModelDialog";
import { OverrideDialog } from "./OverrideDialog";
import "./models.css";

export function ModelsPage() {
  const t = useT();
  const models = useModels();
  const accounts = useAccounts();
  const actions = useAppActions();
  const [filter, setFilter] = useState<ModelFilter>(DEFAULT_MODEL_FILTER);
  const [editingKey, setEditingKey] = useState<string | null>(null);
  const [addingManual, setAddingManual] = useState(false);
  const [discovering, setDiscovering] = useState(false);

  const all = useMemo(() => models.data ?? [], [models.data]);
  const visible = useMemo(() => filterModels(all, filter), [all, filter]);
  const win = useWindowedList({ count: visible.length, estimatedRowHeight: 56 });
  const providers = useMemo(() => {
    const seen = new Map<ProviderKind, string>();
    for (const m of all) seen.set(m.provider, m.provider_name);
    return [...seen.entries()].sort((a, b) => a[1].localeCompare(b[1]));
  }, [all]);
  // Look the edited model up by key so the dialog always shows current registry data.
  const editing = editingKey ? all.find((m) => modelKey(m.account_id, m.info.model_id) === editingKey) : undefined;
  const patch = (p: Partial<ModelFilter>) => setFilter((f) => ({ ...f, ...p }));
  const filtered = JSON.stringify(filter) !== JSON.stringify(DEFAULT_MODEL_FILTER);
  const hasAccounts = (accounts.data ?? []).length > 0;

  const discover = async () => {
    setDiscovering(true);
    try {
      await actions.discoverAll();
    } finally {
      setDiscovering(false);
    }
  };

  return (
    <Page
      wide
      title={t("nav.area.models.label")}
      description={t("aiModels.description")}
      actions={
        hasAccounts && (
          <>
            <Button variant="ghost" icon={Plus} onClick={() => setAddingManual(true)}>
              {t("aiModels.addByHand")}
            </Button>
            {/* With an empty list the same button stands in the middle of the page. */}
            {all.length > 0 && (
              <Button variant="primary" icon={RefreshCw} onClick={() => void discover()} busy={discovering}>
                {t("aiModels.refresh")}
              </Button>
            )}
          </>
        )
      }
    >
      {all.length > 0 && (
        <div className="models-tools">
          <div className="toolbar">
            <div className="search">
              <Search size={14} aria-hidden />
              <input className="input" placeholder={t("models.searchPlaceholder")} value={filter.search} onChange={(e) => patch({ search: e.target.value })} aria-label={t("models.searchModels")} />
            </div>
            <Switch checked={!filter.includeInactive} onChange={(v) => patch({ includeInactive: !v })} label={t("models.usableOnly")} />
          </div>
          <Disclosure inline title={t("aiModels.moreFilters")}>
            <div className="toolbar">
              <select className="select" value={filter.provider} onChange={(e) => patch({ provider: e.target.value as ModelFilter["provider"] })} aria-label={t("models.provider")}>
                <option value="all">{t("models.allProviders")}</option>
                {providers.map(([kind, name]) => (
                  <option key={kind} value={kind}>
                    {name}
                  </option>
                ))}
              </select>
              <select className="select" value={filter.capability} onChange={(e) => patch({ capability: e.target.value as CapabilityKey | "any" })} aria-label={t("models.capability")}>
                <option value="any">{t("models.anyCapability")}</option>
                {CAPABILITIES.map((c) => (
                  <option key={c.key} value={c.key}>
                    {t("models.knownToSupport", { capability: c.label })}
                  </option>
                ))}
              </select>
              <button type="button" className="chip" aria-pressed={filter.localOnly} onClick={() => patch({ localOnly: !filter.localOnly })}>
                {t("models.local")}
              </button>
              <button type="button" className="chip" aria-pressed={filter.freeOnly} onClick={() => patch({ freeOnly: !filter.freeOnly })} title={t("models.freeTitle")}>
                {t("models.free")}
              </button>
            </div>
          </Disclosure>
        </div>
      )}

      {models.error && <ErrorState error={models.error} title={t("models.loadFailed")} onRetry={() => void models.refetch()} />}

      <section className="panel">
        {models.isPending ? (
          <Skeleton lines={6} />
        ) : all.length === 0 ? (
          <EmptyState
            icon={Bot}
            title={t("modelCatalog.noModelsYet")}
            actions={
              hasAccounts ? (
                <Button variant="primary" icon={RefreshCw} onClick={() => void discover()} busy={discovering}>
                  {t("aiModels.refresh")}
                </Button>
              ) : (
                <>
                  <Button variant="primary" onClick={actions.openAddAccount}>
                    {t("aiModels.connect")}
                  </Button>
                  <Button variant="ghost" onClick={() => void actions.addMockAccount()}>{t("models.useMock")}</Button>
                </>
              )
            }
          >
            <p>{t(hasAccounts ? "aiModels.emptyBody" : "aiModels.emptyNoAccount")}</p>
          </EmptyState>
        ) : visible.length === 0 ? (
          <EmptyState title={t("models.noMatchTitle")} actions={<Button onClick={() => setFilter(DEFAULT_MODEL_FILTER)}>{t("models.clearFilters")}</Button>}>
            <p>{t("models.registeredTotal", { count: all.length })}</p>
          </EmptyState>
        ) : (
          <div className="table-wrap models-table-wrap">
            <table aria-label={t("models.models")} className="table models-table">
              <thead>
                <tr>
                  <th scope="col">{t("models.col.model")}</th>
                  <th scope="col">{t("aiModels.colFrom")}</th>
                  <th scope="col">{t("aiModels.colCanDo")}</th>
                  <th scope="col" title={t("models.col.priceTitle")}>{t("modelCatalog.price")}</th>
                  <th scope="col">{t("models.col.state")}</th>
                </tr>
              </thead>
              <tbody ref={win.ref} {...win.focusProps}>
                {win.slots.map((s) => {
                  if (s.kind === "gap") return <GapRow key={s.key} size={s.size} span={5} />;
                  const m = visible[s.index];
                  return m && <ModelRow key={modelKey(m.account_id, m.info.model_id)} index={s.index} model={m} onOpen={() => setEditingKey(modelKey(m.account_id, m.info.model_id))} />;
                })}
              </tbody>
            </table>
          </div>
        )}
      </section>
      {all.length > 0 && (
        <p className="faint table-foot">
          {filtered ? t("models.footShown", { visible: visible.length, count: all.length }) : t("models.footTotal", { count: all.length })} {t("models.footHint")}
        </p>
      )}

      {editing && <OverrideDialog model={editing} onClose={() => setEditingKey(null)} />}
      {addingManual && <ManualModelDialog accounts={accounts.data ?? []} onClose={() => setAddingManual(false)} />}
    </Page>
  );
}

function modelState(m: ModelEntry): { label: string; tone: "ok" | "warn" | "neutral"; title: string } {
  const state = (key: string, tone: "ok" | "warn" | "neutral") => ({ label: translate(`models.state.${key}.label`), tone, title: translate(`models.state.${key}.title`) });
  if (m.overrides.disabled) return state("disabled", "neutral");
  if (!m.account_enabled) return state("accountOff", "neutral");
  if (!m.available) return state("notListed", "warn");
  return state("usable", "ok");
}

/** Exported for its accessibility test. */
export function ModelRow({ model: m, index, onOpen }: { model: ModelEntry; index: number; onOpen: () => void }) {
  const t = useT();
  const state = modelState(m);
  const overridden = m.overrides.display_name != null || m.overrides.context_window != null || m.overrides.capabilities != null || m.overrides.pricing != null;
  const renamed = m.info.display_name !== m.info.model_id;
  return (
    <tr
      data-index={index}
      className={`is-clickable${state.tone === "ok" ? "" : " is-dim"}`}
      // The row stays a table row (a role="button" row hides its cells from screen readers); the name is the button.
      onClick={onOpen}
    >
      <td>
        <div className="cell-stack">
          <span className="model-name">
            <button
              type="button"
              className="model-name-btn truncate"
              aria-label={t("models.editDetails", { model: m.info.display_name })}
              onClick={(e) => {
                e.stopPropagation();
                onOpen();
              }}
            >
              {m.info.display_name}
            </button>
            {m.provider === "mock" && <Badge tone="warn">{t("ui.mock")}</Badge>}
            {overridden && <Badge tone="accent" title={t("models.editedTitle")}>{t("models.edited")}</Badge>}
          </span>
          {renamed && <small className="mono truncate">{m.info.model_id}</small>}
          {m.overrides.strengths.length > 0 && <small className="truncate">{t("models.strengths", { list: m.overrides.strengths.join(", ") })}</small>}
        </div>
      </td>
      <td>
        <div className="cell-stack">
          <span className="truncate">{m.account_name}</span>
          <small>
            {m.provider_name}
            {m.local && m.provider !== "mock" && m.provider !== PAIRED_DEVICE ? ` · ${t("models.localSuffix")}` : ""}
          </small>
        </div>
      </td>
      <td>
        <CanDo capabilities={m.info.capabilities} />
      </td>
      <td>
        {m.info.pricing ? (
          <div className="cell-stack">
            <span className="num">{formatPricing(m.info.pricing)}</span>
            <small>
              {t("modelCatalog.perMillion")} · {PRICING_SOURCE_LABEL[m.info.pricing.source]}
            </small>
          </div>
        ) : (
          <span className="faint" title={t("models.costNotComputable")}>
            {t("aiModels.priceUnknown")}
          </span>
        )}
      </td>
      <td>
        <Status tone={state.tone} title={state.title}>
          {state.label}
        </Status>
      </td>
    </tr>
  );
}

/** What the model is known to do, in words. What it cannot do, or nobody reported, is in the details dialog. */
function CanDo({ capabilities }: { capabilities: Capabilities }) {
  const t = useT();
  const known = CAPABILITIES.filter((c) => capabilities[c.key] === "yes");
  // Reported as unable to use tools (Ollama's /api/show says so): work always needs them. Not known is not said,
  // and an embedding model does not chat either.
  const chatOnly = capabilities.tools === "no" && capabilities.embeddings !== "yes" && (
    <Badge tone="warn" title={t("models.chatOnlyTitle")}>
      {t("models.chatOnly")}
    </Badge>
  );
  if (known.length === 0) return chatOnly || <span className="faint">{CAPABILITIES.every((c) => capabilities[c.key] === "unknown") ? t("aiModels.nothingReported") : "–"}</span>;
  return (
    <span className="models-can-do">
      {chatOnly}
      {known.map((c) => (
        <Badge key={c.key} title={c.label}>
          {c.short}
        </Badge>
      ))}
    </span>
  );
}
