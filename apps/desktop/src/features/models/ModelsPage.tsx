import { Bot, Plus, RefreshCw, Search } from "lucide-react";
import { useMemo, useState } from "react";
import { useAppActions } from "@/app/actions";
import { CapabilityLegend, CapabilityRow } from "@/components/domain";
import { GapRow } from "@/components/GapRow";
import { Badge, Button, EmptyState, ErrorState, Page, Skeleton, Switch } from "@/components/ui";
import type { CapabilityKey, ModelEntry, ProviderKind } from "@/lib/api";
import { PRICING_SOURCE_LABEL, formatContext, formatPricing, formatRelative } from "@/lib/format";
import { t as translate, useT } from "@/lib/i18n";
import { CAPABILITIES, DEFAULT_MODEL_FILTER, filterModels, modelKey, type ModelFilter } from "@/lib/models";
import { useAccounts, useModels } from "@/lib/queries";
import { useWindowedList } from "@/lib/useWindowedList";
import { ManualModelDialog } from "./ManualModelDialog";
import { OverrideDialog } from "./OverrideDialog";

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
      description={t("models.description")}
      actions={
        <>
          <Button icon={Plus} onClick={() => setAddingManual(true)} disabled={!hasAccounts}>
            {t("models.addManual")}
          </Button>
          <Button variant="primary" icon={RefreshCw} onClick={() => void discover()} busy={discovering} disabled={!hasAccounts}>
            {t("models.discover")}
          </Button>
        </>
      }
    >
      <div className="toolbar">
        <div className="search">
          <Search size={14} aria-hidden />
          <input className="input" placeholder={t("models.searchPlaceholder")} value={filter.search} onChange={(e) => patch({ search: e.target.value })} aria-label={t("models.searchModels")} />
        </div>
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
        <Switch checked={!filter.includeInactive} onChange={(v) => patch({ includeInactive: !v })} label={t("models.usableOnly")} />
        <span className="toolbar-spacer" />
        <CapabilityLegend />
      </div>

      {models.error && <ErrorState error={models.error} title={t("models.loadFailed")} onRetry={() => void models.refetch()} />}

      <section className="panel">
        {models.isPending ? (
          <Skeleton lines={6} />
        ) : all.length === 0 ? (
          <EmptyState
            icon={Bot}
            title={t(hasAccounts ? "models.noneDiscovered" : "models.noAccounts")}
            actions={
              hasAccounts ? (
                <Button variant="primary" icon={RefreshCw} onClick={() => void discover()} busy={discovering}>
                  {t("models.discover")}
                </Button>
              ) : (
                <>
                  <Button variant="primary" onClick={actions.openAddAccount}>
                    {t("models.addAccount")}
                  </Button>
                  <Button onClick={() => void actions.addMockAccount()}>{t("models.useMock")}</Button>
                </>
              )
            }
          >
            <p>{t(hasAccounts ? "models.discoverBody" : "models.noAccountsBody")}</p>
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
                  <th scope="col">{t("models.account")}</th>
                  <th scope="col" className="col-num">{t("models.col.context")}</th>
                  <th scope="col">{t("models.col.capabilities")}</th>
                  <th scope="col" title={t("models.col.priceTitle")}>{t("models.col.price")}</th>
                  <th scope="col" className="col-num" title={t("models.col.tierTitle")}>
                    {t("models.col.tier")}
                  </th>
                  <th scope="col">{t("models.col.lastVerified")}</th>
                  <th scope="col">{t("models.col.state")}</th>
                </tr>
              </thead>
              <tbody ref={win.ref} {...win.focusProps}>
                {win.slots.map((s) => {
                  if (s.kind === "gap") return <GapRow key={s.key} size={s.size} span={8} />;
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

function ModelRow({ model: m, index, onOpen }: { model: ModelEntry; index: number; onOpen: () => void }) {
  const t = useT();
  const state = modelState(m);
  const overridden = m.overrides.display_name != null || m.overrides.context_window != null || m.overrides.capabilities != null || m.overrides.pricing != null;
  const renamed = m.info.display_name !== m.info.model_id;
  return (
    <tr
      data-index={index}
      className={`is-clickable${state.tone === "ok" ? "" : " is-dim"}`}
      tabIndex={0}
      role="button"
      aria-label={t("models.editDetails", { model: m.info.display_name })}
      onClick={onOpen}
      onKeyDown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onOpen();
        }
      }}
    >
      <td>
        <div className="cell-stack">
          <span className="model-name">
            <span className="truncate">{m.info.display_name}</span>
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
            {m.local && m.provider !== "mock" ? ` · ${t("models.localSuffix")}` : ""}
          </small>
        </div>
      </td>
      <td className="col-num">{m.info.context_window == null ? <span className="faint">{t("common.unknown")}</span> : formatContext(m.info.context_window)}</td>
      <td>
        <CapabilityRow capabilities={m.info.capabilities} />
      </td>
      <td>
        <div className="cell-stack">
          <span className="num">{m.info.pricing ? formatPricing(m.info.pricing) : <span className="faint">{t("common.unknown")}</span>}</span>
          <small>{m.info.pricing ? PRICING_SOURCE_LABEL[m.info.pricing.source] : t("models.costNotComputable")}</small>
        </div>
      </td>
      <td className="col-num">{m.overrides.tier ?? <span className="faint">–</span>}</td>
      <td>{m.last_verified_at ? formatRelative(m.last_verified_at) : <span className="faint">{t("models.neverUsed")}</span>}</td>
      <td>
        <Badge tone={state.tone} title={state.title}>
          {state.label}
        </Badge>
      </td>
    </tr>
  );
}
