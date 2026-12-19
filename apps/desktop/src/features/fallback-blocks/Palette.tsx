/** The block palette: models grouped by provider, with search, plus the Wait and end blocks. */
import { CircleStop, Hand, Hourglass, Plus, Search } from "lucide-react";
import { useId, useMemo, type Ref } from "react";
import { cx } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { TierBadge } from "./ChainBlock";
import { TIER_LABEL, belowMinimum, groupPalette } from "./logic";
import type { ModelOption, Tier } from "./types";

interface PaletteProps {
  models: readonly ModelOption[];
  search: string;
  onSearch: (value: string) => void;
  minimumTier: Tier | null;
  roleLabel: string;
  /** Where new blocks go, for the hint under the heading. */
  insertHint: string;
  onAddModel: (option: ModelOption) => void;
  onAddWait: () => void;
  onAddEnd: (type: "ask_owner" | "stop") => void;
  searchRef?: Ref<HTMLInputElement>;
}

export function Palette(p: PaletteProps) {
  const t = useT();
  const groups = useMemo(() => groupPalette(p.models, p.search), [p.models, p.search]);
  const headingId = useId();
  return (
    <aside className="fb-palette" aria-labelledby={headingId}>
      <h3 id={headingId} className="fb-palette-title">
        {t("fallbackBlocks.blocks")}
      </h3>
      <p className="fb-palette-hint">{p.insertHint}</p>

      <div className="fb-palette-basic">
        <button type="button" className="fb-pal-item fb-pal-wait" onClick={p.onAddWait}>
          <Hourglass size={13} aria-hidden />
          <span>{t("fallbackBlocks.step.wait")}</span>
        </button>
        <button type="button" className="fb-pal-item fb-pal-end" onClick={() => p.onAddEnd("ask_owner")}>
          <Hand size={13} aria-hidden />
          <span>{t("fallbackBlocks.step.ask_owner")}</span>
        </button>
        <button type="button" className="fb-pal-item fb-pal-end" onClick={() => p.onAddEnd("stop")}>
          <CircleStop size={13} aria-hidden />
          <span>{t("fallbackBlocks.step.stop")}</span>
        </button>
      </div>

      <label className="fb-search">
        <Search size={13} aria-hidden />
        <span className="sr-only">{t("fallbackBlocks.searchModels")}</span>
        <input ref={p.searchRef} className="input" type="search" placeholder={t("fallbackBlocks.searchPlaceholder")} value={p.search} onChange={(e) => p.onSearch(e.target.value)} />
      </label>

      {p.models.length === 0 ? (
        <p className="fb-muted">{t("fallbackBlocks.noModels")}</p>
      ) : groups.length === 0 ? (
        <p className="fb-muted">{t("fallbackBlocks.noMatch", { search: p.search })}</p>
      ) : (
        <div className="fb-palette-groups">
          {groups.map((g) => (
            <section key={`${g.local}:${g.provider}`} className="fb-pal-group" aria-label={g.local ? t("fallbackBlocks.groupLocal", { provider: g.provider_name }) : g.provider_name}>
              <h4 className="fb-pal-group-title">
                {g.provider_name}
                {g.local && <span className="fb-local-tag">{t("fallbackBlocks.local")}</span>}
              </h4>
              <ul className="fb-pal-list">
                {g.models.map((m) => {
                  const first = m.accounts[0];
                  if (!first) return null;
                  const low = belowMinimum(m.tier, p.minimumTier);
                  const anyAvailable = m.accounts.some((a) => a.available);
                  return (
                    <li key={m.model_id}>
                      <button
                        type="button"
                        className={cx("fb-pal-item fb-pal-model", low && "is-below", !anyAvailable && "is-unavailable")}
                        onClick={() => p.onAddModel(first)}
                        aria-label={`${m.local ? t("fallbackBlocks.addTryLocal", { model: m.display_name, tier: TIER_LABEL[m.tier] }) : t("fallbackBlocks.addTryAny", { model: m.display_name, provider: g.provider_name, tier: TIER_LABEL[m.tier] })}${low ? t("fallbackBlocks.belowSuffix", { role: p.roleLabel }) : ""}${anyAvailable ? "" : t("fallbackBlocks.unavailableSuffix")}`}
                      >
                        <Plus size={12} aria-hidden />
                        <span className="fb-pal-name">{m.display_name}</span>
                        {!anyAvailable && <span className="fb-pal-flag">{t("fallbackBlocks.unavailableFlag")}</span>}
                        <TierBadge tier={m.tier} />
                      </button>
                      {low && <p className="fb-pal-note">{t("fallbackBlocks.belowNote", { role: p.roleLabel })}</p>}
                    </li>
                  );
                })}
              </ul>
            </section>
          ))}
        </div>
      )}
    </aside>
  );
}
