/**
 * Global search inside the command palette: the typed text is searched across
 * companies, employees, tasks, projects, conversations and messages, and each
 * result becomes a palette row that opens the right screen. Tab cycles the
 * scope between every company and the current one.
 */
import { useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router";
import { cx } from "@/components/ui";
import { SEARCH_KINDS } from "@/lib/api-search";
import { setCurrentCompanyId, useCurrentCompany } from "@/lib/company";
import type { PaletteCommand } from "@/lib/palette";
import { useGlobalSearch } from "@/lib/queries";
import { SEARCH_DELAY_MS, SEARCH_SECTION, searchCompany, searchHint, searchHref, searchable } from "@/lib/search";
import "@/styles/search.css";
import { t } from "@/lib/i18n";

export type SearchScope = "all" | "company";

export function useSearchCommands(query: string, open: boolean) {
  const navigate = useNavigate();
  const { company } = useCurrentCompany();
  const [scope, setScope] = useState<SearchScope>("all");
  const [text, setText] = useState("");

  useEffect(() => {
    if (!open) {
      setText("");
      return;
    }
    const timer = window.setTimeout(() => setText(query.trim()), SEARCH_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [query, open]);

  const companyId = scope === "company" ? (company?.id ?? null) : null;
  const enabled = open && searchable(text);
  const search = useGlobalSearch(text, companyId, enabled);

  const commands = useMemo<PaletteCommand[]>(() => {
    if (!enabled || !search.data || search.data.text !== text) return [];
    const order = (k: string) => SEARCH_KINDS.indexOf(k as (typeof SEARCH_KINDS)[number]);
    return [...search.data.hits]
      .sort((a, b) => order(a.kind) - order(b.kind))
      .map((hit, i) => {
        const href = searchHref(hit.target);
        return {
          id: `search-${hit.kind}-${i}-${href ?? hit.title}`,
          section: SEARCH_SECTION[hit.kind],
          title: hit.title,
          hint: href ? searchHint(hit, companyId === null) : [searchHint(hit, companyId === null), t("records.search.noScreen")].filter(Boolean).join(" · "),
          run: () => {
            if (!href) return;
            const c = searchCompany(hit);
            // Company-scoped screens show the current company: switch to the result's first.
            if (c) setCurrentCompanyId(c);
            void navigate(href);
          },
        };
      });
  }, [enabled, search.data, text, companyId, navigate]);

  const truncated = enabled && search.data?.text === text ? search.data.truncated : [];
  const status = !open || !searchable(query)
    ? null
    : search.isFetching || text !== query.trim()
      ? t("search.searching")
      : search.error
        ? t("search.failed", { error: search.error.message })
        : truncated.length > 0
          ? t("search.more", { kinds: truncated.map((k) => SEARCH_SECTION[k].toLowerCase()).join(", ") })
          : null;

  const cycleScope = () => setScope((s) => (s === "all" && company ? "company" : "all"));

  const scopeRow = (
    <div className="palette-scope" role="group" aria-label={t("search.scope")}>
      <button type="button" className={cx("chip")} aria-pressed={scope === "all"} onClick={() => setScope("all")} tabIndex={-1}>
        {t("search.allCompanies")}
      </button>
      {company && (
        <button type="button" className={cx("chip")} aria-pressed={scope === "company"} onClick={() => setScope("company")} tabIndex={-1}>
          {company.name}
        </button>
      )}
      <span className="palette-search-status" role="status">
        {status}
      </span>
    </div>
  );

  return { commands, scopeRow, cycleScope };
}
