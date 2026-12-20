/**
 * Model catalogue: every model the owner's providers offer, searchable and
 * filterable, with honest prices, access tiers and capabilities, and the
 * owner's own settings (favourite, enabled, limits).
 *
 * All data comes through the `api` prop (see types.ts and README.md). Nothing
 * but a loading or error state is shown until it has arrived; there is no
 * sample data.
 */
import { ChevronLeft, ChevronRight, Layers, Plus, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, Page, Skeleton, Spinner } from "@/components/ui";
import { plural, t as translate, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { FilterBar } from "./FilterBar";
import { LimitsDialog } from "./LimitsDialog";
import { ManualModelDialog } from "./ManualModelDialog";
import { ModelRow } from "./ModelRow";
import { RefreshReport } from "./RefreshReport";
import {
  DEFAULT_FILTERS,
  PAGE_SIZE,
  providerLabel,
  activeFilterCount,
  clearFilters,
  entryId,
  entryKey,
  failedListings,
  formatDate,
  lastSynced,
  pageInfo,
  resultsLiveText,
  patchFilters,
  queryKey,
  refreshSummary,
  relativeTime,
  replaceEntry,
  toQuery,
  toggleCapability,
  type CatalogFilters,
} from "./logic";
import type { AccountOption, CatalogEntry, CompanyOption, LimitsPatch, ManualModel, ManualPatch, ModelCatalogApi, ModelPage, RefreshResult, Scope, ScopeListingStatus } from "./types";
import "./model-catalog.css";

export interface ModelCatalogProps {
  api: ModelCatalogApi;
  /** Clock, for "New" badges and "last synced". Defaults to the system clock. */
  now?: () => Date;
  pageSize?: number;
}

const systemNow = () => new Date();
const TITLE = () => translate("modelCatalog.title");
const DESCRIPTION = () => translate("aiModels.catalogDescription");

type Load =
  | { status: "loading" }
  | { status: "error"; error: unknown }
  | { status: "ready"; page: ModelPage; statuses: ScopeListingStatus[]; accounts: AccountOption[]; companies: CompanyOption[] | null };

export function ModelCatalog({ api, now = systemNow, pageSize = PAGE_SIZE }: ModelCatalogProps) {
  const t = useT();
  const [load, setLoad] = useState<Load>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let live = true;
    setLoad({ status: "loading" });
    Promise.all([
      api.search(toQuery(DEFAULT_FILTERS, now(), pageSize)),
      api.listingStatus(),
      api.listAccounts ? api.listAccounts().catch(() => []) : Promise.resolve([]),
      api.listCompanies ? api.listCompanies().catch(() => null) : Promise.resolve(null),
    ]).then(
      ([page, statuses, accounts, companies]) => {
        if (live) setLoad({ status: "ready", page, statuses, accounts, companies });
      },
      (error: unknown) => {
        if (live) setLoad({ status: "error", error });
      },
    );
    return () => {
      live = false;
    };
    // `now` is a clock, not an input: changing it must not reload.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [api, pageSize, attempt]);

  if (load.status === "loading")
    return (
      <Page title={TITLE()} description={DESCRIPTION()} wide>
        <Skeleton lines={6} />
      </Page>
    );
  if (load.status === "error")
    return (
      <Page title={TITLE()} description={DESCRIPTION()} wide>
        <ErrorState error={load.error} title={t("modelCatalog.loadError")} onRetry={() => setAttempt((a) => a + 1)} />
      </Page>
    );
  return <ModelCatalogBody api={api} now={now} pageSize={pageSize} initialPage={load.page} initialStatuses={load.statuses} accounts={load.accounts} companies={load.companies} />;
}

export interface ModelCatalogBodyProps {
  api: ModelCatalogApi;
  now: () => Date;
  pageSize: number;
  /** The first page for `DEFAULT_FILTERS`. */
  initialPage: ModelPage;
  initialStatuses: ScopeListingStatus[];
  accounts: AccountOption[];
  companies: CompanyOption[] | null;
  /** The last refresh's result, for its skipped models and rejected prices (tests set it). */
  initialRefresh?: RefreshResult | null;
}

const SEARCH_DEBOUNCE_MS = 250;

/** The screen once the first page has arrived. */
export function ModelCatalogBody({ api, now, pageSize, initialPage, initialStatuses, accounts, companies, initialRefresh = null }: ModelCatalogBodyProps) {
  const t = useT();
  const [filters, setFilters] = useState<CatalogFilters>(DEFAULT_FILTERS);
  const [text, setText] = useState(DEFAULT_FILTERS.text);
  const [page, setPage] = useState<ModelPage>(initialPage);
  const [fetching, setFetching] = useState(false);
  const [fetchError, setFetchError] = useState<unknown>(null);
  const [reloadTick, setReloadTick] = useState(0);
  const [statuses, setStatuses] = useState(initialStatuses);
  const [refreshing, setRefreshing] = useState(false);
  const [lastRefresh, setLastRefresh] = useState<RefreshResult | null>(initialRefresh);
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  const [manual, setManual] = useState<{ open: boolean; entry: CatalogEntry | null }>({ open: false, entry: null });
  const [limitsFor, setLimitsFor] = useState<CatalogEntry | null>(null);
  const [removeFor, setRemoveFor] = useState<CatalogEntry | null>(null);
  const [removing, setRemoving] = useState(false);
  const [families, setFamilies] = useState<string[]>(() => familiesOf(initialPage.items, []));

  const clock = now();
  const accountNames = useMemo(() => new Map(accounts.map((a) => [a.id, a.name])), [accounts]);
  const companyNames = useMemo(() => (companies ? new Map(companies.map((c) => [c.id, c.name])) : undefined), [companies]);

  // Debounce typing into the search box.
  useEffect(() => {
    if (filters.text === text) return;
    const timer = setTimeout(() => setText(filters.text), SEARCH_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [filters.text, text]);

  const query = toQuery({ ...filters, text }, clock, pageSize);
  const key = queryKey(query);
  const lastKey = useRef(queryKey(toQuery(DEFAULT_FILTERS, clock, pageSize)));
  const lastTick = useRef(0);
  const seq = useRef(0);
  const latestQuery = useRef(query);
  latestQuery.current = query;

  useEffect(() => {
    if (key === lastKey.current && reloadTick === lastTick.current) return;
    lastKey.current = key;
    lastTick.current = reloadTick;
    const mine = ++seq.current;
    setFetching(true);
    setFetchError(null);
    api.search(latestQuery.current).then(
      (p) => {
        if (mine !== seq.current) return;
        setPage(p);
        setFamilies((f) => familiesOf(p.items, f));
        setFetching(false);
      },
      (e: unknown) => {
        if (mine !== seq.current) return;
        setFetchError(e);
        setFetching(false);
      },
    );
  }, [api, key, reloadTick]);

  const change = useCallback((patch: Partial<CatalogFilters>) => setFilters((f) => patchFilters(f, patch)), []);
  const reload = useCallback(() => setReloadTick((t) => t + 1), []);

  async function withBusy(e: CatalogEntry, run: () => Promise<CatalogEntry>, failTitle: string) {
    const id = entryId(e);
    setBusy((s) => new Set(s).add(id));
    try {
      const updated = await run();
      setPage((p) => ({ ...p, items: replaceEntry(p.items, updated) }));
    } catch (err) {
      toast("error", failTitle, err instanceof Error ? err.message : String(err));
    } finally {
      setBusy((s) => {
        const n = new Set(s);
        n.delete(id);
        return n;
      });
    }
  }

  const onFavourite = (e: CatalogEntry, v: boolean) => void withBusy(e, () => api.setFavourite(entryKey(e), v), v ? t("modelCatalog.favAddError") : t("modelCatalog.favRemoveError"));
  const onEnabled = (e: CatalogEntry, v: boolean) => void withBusy(e, () => api.setEnabled(entryKey(e), v), v ? t("modelCatalog.enableError") : t("modelCatalog.disableError"));

  async function onSaveLimits(e: CatalogEntry, patch: LimitsPatch) {
    const updated = await api.setLimits(entryKey(e), patch);
    setPage((p) => ({ ...p, items: replaceEntry(p.items, updated) }));
    toast("success", t("modelCatalog.limitsSaved"), updated.display_name);
  }

  async function onAdd(scope: Scope, model: ManualModel) {
    const added = await api.addManualModel(scope, model);
    toast("success", t("modelCatalog.modelAdded"), `${added.display_name} (${providerLabel(added.provider)})`);
    reload();
  }

  async function onEdit(e: CatalogEntry, patch: ManualPatch) {
    const updated = await api.editManualModel(entryKey(e), patch);
    setPage((p) => ({ ...p, items: replaceEntry(p.items, updated) }));
    toast("success", t("modelCatalog.modelSaved"), updated.display_name);
  }

  async function confirmRemove() {
    if (!removeFor) return;
    setRemoving(true);
    try {
      await api.removeManualModel(entryKey(removeFor));
      toast("success", t("modelCatalog.modelRemoved"), removeFor.display_name);
      setRemoveFor(null);
      reload();
    } catch (err) {
      toast("error", t("modelCatalog.removeError"), err instanceof Error ? err.message : String(err));
    } finally {
      setRemoving(false);
    }
  }

  async function onRefresh() {
    setRefreshing(true);
    try {
      const result = await api.refresh();
      setLastRefresh(result);
      const failed = result.outcomes.some((o) => o.outcome.outcome === "listing_failed");
      toast(failed ? "error" : "success", t("modelCatalog.listsRefreshed"), refreshSummary(result));
      try {
        setStatuses(await api.listingStatus());
      } catch {
        // The list itself still reloads; the sync time catches up on the next refresh.
      }
      reload();
    } catch (err) {
      toast("error", t("modelCatalog.refreshError"), err instanceof Error ? err.message : String(err));
    } finally {
      setRefreshing(false);
    }
  }

  const synced = lastSynced(statuses);
  const syncedText = synced ? t("modelCatalog.lastSynced", { when: relativeTime(synced, clock) ?? "" }) : t("modelCatalog.neverSynced");
  const failures = failedListings(statuses);
  const info = pageInfo(page);
  const filtered = activeFilterCount(filters) > 0;

  return (
    <Page
      title={TITLE()}
      description={DESCRIPTION()}
      wide
      actions={
        <>
          <span className="mc-synced" title={synced ? (formatDate(synced) ?? undefined) : undefined}>
            {syncedText}
          </span>
          <Button variant="ghost" icon={Plus} onClick={() => setManual({ open: true, entry: null })}>
            {t("modelCatalog.addManually")}
          </Button>
          <Button variant="primary" icon={RefreshCw} busy={refreshing} onClick={() => void onRefresh()}>
            {t("modelCatalog.refresh")}
          </Button>
        </>
      }
    >
      <div className="mc-screen">
        {failures.length > 0 && (
          <div className="mc-listing-failures" role="status">
            <strong>
              {plural("modelCatalog.listFailures", failures.length)}
            </strong>
            <ul>
              {failures.map((f) => (
                <li key={scopeId(f.scope)}>
                  {providerLabel(f.scope.provider)}
                  {f.scope.kind === "account" ? ` (${accountNames.get(f.scope.id) ?? t("modelCatalog.accountFallback")})` : ""}: <span className="selectable">{f.status.last_error}</span>
                </li>
              ))}
            </ul>
          </div>
        )}

        <RefreshReport result={lastRefresh} accountNames={accountNames} onDismiss={() => setLastRefresh(null)} />

        <FilterBar filters={filters} families={families} onChange={change} onToggleCapability={(c) => setFilters((f) => toggleCapability(f, c))} onClear={() => setFilters(clearFilters)} />

        <div className="mc-list-head">
          <span aria-live="polite">{fetchError != null ? info.label : resultsLiveText(info, page.total, filtered)}</span>
          {fetching && <Spinner label={t("modelCatalog.updating")} />}
        </div>

        {fetchError != null ? (
          <ErrorState error={fetchError} title={t("modelCatalog.searchFailed")} onRetry={reload} compact />
        ) : page.items.length === 0 ? (
          filtered ? (
            <EmptyState icon={Layers} title={t("modelCatalog.noMatch")} actions={<Button onClick={() => setFilters(clearFilters)}>{t("modelCatalog.clearAll")}</Button>} />
          ) : (
            <EmptyState icon={Layers} title={t("modelCatalog.noModelsYet")}>
              {t("modelCatalog.noModelsBody")}
            </EmptyState>
          )
        ) : (
          <div className="mc-list" aria-busy={fetching || undefined}>
            {page.items.map((e) => (
              <ModelRow
                key={entryId(e)}
                entry={e}
                now={clock}
                accountName={e.account_id ? accountNames.get(e.account_id) : null}
                companyNames={companyNames}
                busy={busy.has(entryId(e))}
                onFavourite={onFavourite}
                onEnabled={onEnabled}
                onLimits={setLimitsFor}
                onEdit={(x) => setManual({ open: true, entry: x })}
                onRemove={setRemoveFor}
              />
            ))}
          </div>
        )}

        {(info.canPrev || info.canNext) && (
          <nav className="mc-pager" aria-label={t("modelCatalog.pages")}>
            <Button size="sm" icon={ChevronLeft} disabled={!info.canPrev || fetching} onClick={() => change({ page: Math.max(0, filters.page - 1) })}>
              {t("modelCatalog.previous")}
            </Button>
            <span>{info.label}</span>
            <Button size="sm" icon={ChevronRight} disabled={!info.canNext || fetching} onClick={() => change({ page: filters.page + 1 })}>
              {t("modelCatalog.next")}
            </Button>
          </nav>
        )}
      </div>

      <ManualModelDialog open={manual.open} entry={manual.entry} accounts={accounts} onClose={() => setManual({ open: false, entry: null })} onAdd={onAdd} onEdit={onEdit} />
      <LimitsDialog entry={limitsFor} companies={companies} onClose={() => setLimitsFor(null)} onSave={onSaveLimits} />
      <ConfirmDialog open={removeFor != null} onClose={() => setRemoveFor(null)} onConfirm={() => void confirmRemove()} title={t("modelCatalog.removeTitle")} confirmLabel={t("modelCatalog.remove")} danger busy={removing}>
        {removeFor && (
          <p>
            {t("modelCatalog.removeBody", { name: removeFor.display_name, id: removeFor.model_id })}
          </p>
        )}
      </ConfirmDialog>
    </Page>
  );
}

function scopeId(s: Scope): string {
  return s.kind === "account" ? `${s.provider}/${s.id}` : `${s.provider}/*`;
}

function familiesOf(items: CatalogEntry[], known: string[]): string[] {
  const set = new Set(known);
  for (const e of items) if (e.family) set.add(e.family);
  return set.size === known.length ? known : [...set].sort();
}
