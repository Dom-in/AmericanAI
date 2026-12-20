/** Search and provider up front, the other filters and the sort one click away. Controlled: the parent owns the state. */
import { Search, X } from "lucide-react";
import { Disclosure } from "@/components/Disclosure";
import { Button } from "@/components/ui";
import { localizeFields, plural, useT } from "@/lib/i18n";
import { FILTER_CAPABILITIES, CAPABILITY_LABEL, providerLabel, SORT_LABEL, TIER_FILTER_LABEL, activeFilterCount, type CatalogFilters } from "./logic";
import { ACCESS_TIERS, PROVIDER_KINDS, SORT_KEYS, type AccessTier, type Capability, type ProviderKind, type SortKey } from "./types";

export interface FilterBarProps {
  filters: CatalogFilters;
  /** Families seen so far, offered as suggestions. */
  families: string[];
  onChange: (patch: Partial<CatalogFilters>) => void;
  onToggleCapability: (c: Capability) => void;
  onClear: () => void;
}

const TOGGLES: { key: "localOnly" | "availableOnly" | "favouritesOnly" | "enabledOnly" | "newOnly"; label: string }[] = [
  { key: "favouritesOnly", label: "Favourites" },
  { key: "enabledOnly", label: "Enabled" },
  { key: "availableOnly", label: "Available" },
  { key: "localOnly", label: "Local" },
  { key: "newOnly", label: "New this week" },
];
for (const toggle of TOGGLES) localizeFields(toggle, `modelCatalog.toggle.${toggle.key}`, ["label"]);

export function FilterBar({ filters, families, onChange, onToggleCapability, onClear }: FilterBarProps) {
  const t = useT();
  const active = activeFilterCount(filters);
  const familyListId = "mc-families";
  return (
    <div className="mc-filters" role="search" aria-label={t("modelCatalog.filtersLabel")}>
      <div className="mc-filter-row">
        <div className="mc-search">
          <Search size={14} aria-hidden className="mc-search-icon" />
          <input className="input" type="search" placeholder={t("modelCatalog.searchPlaceholder")} aria-label={t("modelCatalog.searchLabel")} value={filters.text} maxLength={200} onChange={(e) => onChange({ text: e.target.value })} />
        </div>
        <select className="select" aria-label={t("modelCatalog.provider")} value={filters.provider} onChange={(e) => onChange({ provider: e.target.value as ProviderKind | "" })}>
          <option value="">{t("modelCatalog.allProviders")}</option>
          {PROVIDER_KINDS.map((k) => (
            <option key={k} value={k}>
              {providerLabel(k)}
            </option>
          ))}
        </select>
        {active > 0 && (
          <Button size="sm" variant="ghost" icon={X} onClick={onClear}>
            {plural("modelCatalog.clearFilters", active)}
          </Button>
        )}
      </div>
      <Disclosure inline title={t("aiModels.moreFilters")}>
        <div className="mc-filter-more">
          <div className="mc-filter-row">
            <input className="input mc-family" aria-label={t("modelCatalog.family")} placeholder={t("modelCatalog.family")} list={familyListId} value={filters.family} onChange={(e) => onChange({ family: e.target.value })} />
            <datalist id={familyListId}>
              {families.map((f) => (
                <option key={f} value={f} />
              ))}
            </datalist>
            <select className="select" aria-label={t("modelCatalog.access")} value={filters.tier} onChange={(e) => onChange({ tier: e.target.value as AccessTier | "" })}>
              <option value="">{t("modelCatalog.anyAccess")}</option>
              {ACCESS_TIERS.map((tier) => (
                <option key={tier} value={tier}>
                  {TIER_FILTER_LABEL[tier]}
                </option>
              ))}
            </select>
            <label className="mc-sort">
              <span>{t("modelCatalog.sort")}</span>
              <select className="select" value={filters.sort} onChange={(e) => onChange({ sort: e.target.value as SortKey })}>
                {SORT_KEYS.map((s) => (
                  <option key={s} value={s}>
                    {SORT_LABEL[s]}
                  </option>
                ))}
              </select>
            </label>
          </div>
          <div className="mc-filter-row">
            <div className="mc-chip-group" role="group" aria-label={t("modelCatalog.mustSupport")}>
              <span className="mc-chip-group-label">{t("modelCatalog.mustSupport")}</span>
              {FILTER_CAPABILITIES.map((c) => (
                <button key={c} type="button" className="chip" aria-pressed={filters.capabilities.includes(c)} onClick={() => onToggleCapability(c)}>
                  {CAPABILITY_LABEL[c]}
                </button>
              ))}
            </div>
            <div className="mc-chip-group" role="group" aria-label={t("modelCatalog.onlyShow")}>
              <span className="mc-chip-group-label">{t("modelCatalog.only")}</span>
              {TOGGLES.map((toggle) => (
                <button key={toggle.key} type="button" className="chip" aria-pressed={filters[toggle.key]} onClick={() => onChange({ [toggle.key]: !filters[toggle.key] })}>
                  {toggle.label}
                </button>
              ))}
            </div>
          </div>
        </div>
      </Disclosure>
    </div>
  );
}
