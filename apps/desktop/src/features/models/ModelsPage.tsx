import { Bot, Plus, RefreshCw, Search } from "lucide-react";
import { useMemo, useState } from "react";
import { useAppActions } from "@/app/actions";
import { CapabilityLegend, CapabilityRow } from "@/components/domain";
import { Badge, Button, EmptyState, ErrorState, Page, Skeleton, Switch } from "@/components/ui";
import type { CapabilityKey, ModelEntry, ProviderKind } from "@/lib/api";
import { PRICING_SOURCE_LABEL, formatContext, formatPricing, formatRelative, plural } from "@/lib/format";
import { CAPABILITIES, DEFAULT_MODEL_FILTER, filterModels, modelKey, type ModelFilter } from "@/lib/models";
import { useAccounts, useModels } from "@/lib/queries";
import { ManualModelDialog } from "./ManualModelDialog";
import { OverrideDialog } from "./OverrideDialog";

export function ModelsPage() {
  const models = useModels();
  const accounts = useAccounts();
  const actions = useAppActions();
  const [filter, setFilter] = useState<ModelFilter>(DEFAULT_MODEL_FILTER);
  const [editingKey, setEditingKey] = useState<string | null>(null);
  const [addingManual, setAddingManual] = useState(false);
  const [discovering, setDiscovering] = useState(false);

  const all = useMemo(() => models.data ?? [], [models.data]);
  const visible = useMemo(() => filterModels(all, filter), [all, filter]);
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
      title="AI Models"
      description="Every model your accounts report, discovered live. Nothing here is a built-in list: what a provider does not report is shown as unknown until you set it."
      actions={
        <>
          <Button icon={Plus} onClick={() => setAddingManual(true)} disabled={!hasAccounts}>
            Add model manually
          </Button>
          <Button variant="primary" icon={RefreshCw} onClick={() => void discover()} busy={discovering} disabled={!hasAccounts}>
            Discover models
          </Button>
        </>
      }
    >
      <div className="toolbar">
        <div className="search">
          <Search size={14} aria-hidden />
          <input className="input" placeholder="Search model, account or strength" value={filter.search} onChange={(e) => patch({ search: e.target.value })} aria-label="Search models" />
        </div>
        <select className="select" value={filter.provider} onChange={(e) => patch({ provider: e.target.value as ModelFilter["provider"] })} aria-label="Provider">
          <option value="all">All providers</option>
          {providers.map(([kind, name]) => (
            <option key={kind} value={kind}>
              {name}
            </option>
          ))}
        </select>
        <select className="select" value={filter.capability} onChange={(e) => patch({ capability: e.target.value as CapabilityKey | "any" })} aria-label="Capability">
          <option value="any">Any capability</option>
          {CAPABILITIES.map((c) => (
            <option key={c.key} value={c.key}>
              Known to support: {c.label}
            </option>
          ))}
        </select>
        <button type="button" className="chip" aria-pressed={filter.localOnly} onClick={() => patch({ localOnly: !filter.localOnly })}>
          Local
        </button>
        <button type="button" className="chip" aria-pressed={filter.freeOnly} onClick={() => patch({ freeOnly: !filter.freeOnly })} title="Pricing is known and zero. Unknown pricing is not counted as free.">
          Free
        </button>
        <Switch checked={!filter.includeInactive} onChange={(v) => patch({ includeInactive: !v })} label="Usable only" />
        <span className="toolbar-spacer" />
        <CapabilityLegend />
      </div>

      {models.error && <ErrorState error={models.error} title="The model registry could not be loaded" onRetry={() => void models.refetch()} />}

      <section className="panel">
        {models.isPending ? (
          <Skeleton lines={6} />
        ) : all.length === 0 ? (
          <EmptyState
            icon={Bot}
            title={hasAccounts ? "No models discovered yet" : "No accounts to discover models from"}
            actions={
              hasAccounts ? (
                <Button variant="primary" icon={RefreshCw} onClick={() => void discover()} busy={discovering}>
                  Discover models
                </Button>
              ) : (
                <>
                  <Button variant="primary" onClick={actions.openAddAccount}>
                    Add an account
                  </Button>
                  <Button onClick={() => void actions.addMockAccount()}>Use the offline mock provider</Button>
                </>
              )
            }
          >
            <p>{hasAccounts ? "Discovery asks each enabled account which models it offers and records what the provider reports about them." : "Models come from the accounts you connect. Add one and its models are listed here automatically."}</p>
          </EmptyState>
        ) : visible.length === 0 ? (
          <EmptyState title="No model matches these filters" actions={<Button onClick={() => setFilter(DEFAULT_MODEL_FILTER)}>Clear filters</Button>}>
            <p>{plural(all.length, "model")} registered in total.</p>
          </EmptyState>
        ) : (
          <div className="table-wrap models-table-wrap">
            <table className="table models-table">
              <thead>
                <tr>
                  <th>Model</th>
                  <th>Account</th>
                  <th className="col-num">Context</th>
                  <th>Capabilities</th>
                  <th title="US dollars per million input / output tokens">Price per MTok (in / out)</th>
                  <th className="col-num" title="Your rating, 1 (light) to 5 (frontier)">
                    Tier
                  </th>
                  <th>Last verified</th>
                  <th>State</th>
                </tr>
              </thead>
              <tbody>
                {visible.map((m) => (
                  <ModelRow key={modelKey(m.account_id, m.info.model_id)} model={m} onOpen={() => setEditingKey(modelKey(m.account_id, m.info.model_id))} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
      {all.length > 0 && (
        <p className="faint table-foot">
          {filtered ? `${visible.length} of ${plural(all.length, "model")} shown.` : `${plural(all.length, "model")}.`} Select a row to correct its details or exclude it.
        </p>
      )}

      {editing && <OverrideDialog model={editing} onClose={() => setEditingKey(null)} />}
      {addingManual && <ManualModelDialog accounts={accounts.data ?? []} onClose={() => setAddingManual(false)} />}
    </Page>
  );
}

function modelState(m: ModelEntry): { label: string; tone: "ok" | "warn" | "neutral"; title: string } {
  if (m.overrides.disabled) return { label: "Disabled", tone: "neutral", title: "You excluded this model from routing and from the model picker." };
  if (!m.account_enabled) return { label: "Account off", tone: "neutral", title: "The account this model belongs to is disabled." };
  if (!m.available) return { label: "Not listed", tone: "warn", title: "The account's most recent listing no longer includes this model." };
  return { label: "Usable", tone: "ok", title: "Listed by the account and enabled." };
}

function ModelRow({ model: m, onOpen }: { model: ModelEntry; onOpen: () => void }) {
  const state = modelState(m);
  const overridden = m.overrides.display_name != null || m.overrides.context_window != null || m.overrides.capabilities != null || m.overrides.pricing != null;
  const renamed = m.info.display_name !== m.info.model_id;
  return (
    <tr
      className={`is-clickable${state.tone === "ok" ? "" : " is-dim"}`}
      tabIndex={0}
      role="button"
      aria-label={`Edit details of ${m.info.display_name}`}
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
            {m.provider === "mock" && <Badge tone="warn">Mock</Badge>}
            {overridden && <Badge tone="accent" title="You have corrected some of this model's details">Edited</Badge>}
          </span>
          {renamed && <small className="mono truncate">{m.info.model_id}</small>}
          {m.overrides.strengths.length > 0 && <small className="truncate">Strengths: {m.overrides.strengths.join(", ")}</small>}
        </div>
      </td>
      <td>
        <div className="cell-stack">
          <span className="truncate">{m.account_name}</span>
          <small>
            {m.provider_name}
            {m.local && m.provider !== "mock" ? " · local" : ""}
          </small>
        </div>
      </td>
      <td className="col-num">{m.info.context_window == null ? <span className="faint">unknown</span> : formatContext(m.info.context_window)}</td>
      <td>
        <CapabilityRow capabilities={m.info.capabilities} />
      </td>
      <td>
        <div className="cell-stack">
          <span className="num">{m.info.pricing ? formatPricing(m.info.pricing) : <span className="faint">unknown</span>}</span>
          <small>{m.info.pricing ? PRICING_SOURCE_LABEL[m.info.pricing.source] : "cost of requests cannot be computed"}</small>
        </div>
      </td>
      <td className="col-num">{m.overrides.tier ?? <span className="faint">–</span>}</td>
      <td>{m.last_verified_at ? formatRelative(m.last_verified_at) : <span className="faint">never used</span>}</td>
      <td>
        <Badge tone={state.tone} title={state.title}>
          {state.label}
        </Badge>
      </td>
    </tr>
  );
}
