import { Check, ChevronDown, Search } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { Link } from "react-router";
import { Badge, cx } from "@/components/ui";
import type { ModelEntry } from "@/lib/api";
import { formatContext, formatPricing } from "@/lib/format";
import { debouncedAnnouncer, resultCountText } from "@/lib/announce";
import { useT } from "@/lib/i18n";
import { cycleIndex } from "@/lib/palette";
import { DEFAULT_MODEL_FILTER, filterModels, groupByAccount, isSelectable, modelKey } from "@/lib/models";
import { rich } from "@/components/RichText";

interface Props {
  models: readonly ModelEntry[];
  selected: ModelEntry | undefined;
  /** Shown when the stored selection no longer exists or is not usable. */
  staleLabel: string | null;
  onSelect: (model: ModelEntry) => void;
  disabled?: boolean;
}

/** Chooses the account and model for the next turn. Works at any point in a conversation. */
export function ModelPicker({ models, selected, staleLabel, onSelect, disabled }: Props) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const [active, setActive] = useState(0);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const baseId = useId();
  const listId = `${baseId}-list`;
  const optionId = (m: ModelEntry) => `${baseId}-${modelKey(m.account_id, m.info.model_id)}`.replace(/[^\w-]/g, "_");
  const selectable = useMemo(() => models.filter(isSelectable), [models]);
  const groups = useMemo(() => groupByAccount(filterModels(selectable, { ...DEFAULT_MODEL_FILTER, search })), [selectable, search]);
  const ordered = useMemo(() => groups.flatMap((g) => g.models), [groups]);
  const isSelected = (m: ModelEntry) => selected != null && modelKey(selected.account_id, selected.info.model_id) === modelKey(m.account_id, m.info.model_id);

  const close = (returnFocus: boolean) => {
    setOpen(false);
    setSearch("");
    if (returnFocus) triggerRef.current?.focus();
  };

  const openPicker = () => {
    const current = selected ? ordered.findIndex(isSelected) : -1;
    setActive(current >= 0 ? current : 0);
    setOpen(true);
  };

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) close(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [open]);

  useEffect(() => setActive(0), [search]);

  // The match count is spoken once typing pauses.
  const [countAnnouncer] = useState(() => debouncedAnnouncer(400));
  useEffect(() => {
    if (!open || search.trim() === "") return countAnnouncer.cancel();
    countAnnouncer.push(resultCountText(ordered.length, "model"));
  }, [open, search, ordered.length, countAnnouncer]);
  useEffect(() => () => countAnnouncer.cancel(), [countAnnouncer]);

  useEffect(() => {
    if (open) listRef.current?.querySelector<HTMLElement>('[data-active="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active, open]);

  const choose = (m: ModelEntry | undefined) => {
    if (!m) return;
    onSelect(m);
    close(true);
  };

  const activeModel = ordered[active];
  const accountsLink = <Link to="/connections">{t("nav.area.connections.label")}</Link>;
  const modelsLink = <Link to="/models">{t("nav.area.models.label")}</Link>;

  return (
    <div
      className="model-picker"
      ref={rootRef}
      onKeyDown={(e) => {
        if (e.key === "Escape" && open) {
          e.stopPropagation();
          close(true);
        }
      }}
      onBlur={(e) => {
        // Tabbing out of the popup closes it; focus has already moved on, so it is left there.
        if (open && !rootRef.current?.contains(e.relatedTarget as Node | null) && e.relatedTarget !== null) close(false);
      }}
    >
      <button
        ref={triggerRef}
        type="button"
        className={cx("model-picker-btn", !selected && "is-unset")}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={selected ? t("workspace.pickerLabel", { model: selected.info.display_name, account: selected.account_name }) : undefined}
        disabled={disabled}
        onClick={() => (open ? close(false) : openPicker())}
        onKeyDown={(e) => {
          if (!open && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
            e.preventDefault();
            openPicker();
          }
        }}
        title={t("workspace.pickerTitle")}
      >
        {selected ? (
          <>
            <span className="truncate">{selected.info.display_name}</span>
            <span className="faint truncate">{selected.account_name}</span>
            {selected.provider === "mock" && <Badge tone="warn">{t("ui.mock")}</Badge>}
          </>
        ) : (
          <span className="truncate">{staleLabel ? t("workspace.staleUnavailable", { model: staleLabel }) : t("workspace.chooseModel")}</span>
        )}
        <ChevronDown size={14} aria-hidden />
      </button>
      {open && (
        <div className="model-picker-pop" role="dialog" aria-label={t("workspace.chooseModel")}>
          <div className="search">
            <Search size={14} aria-hidden />
            <input
              className="input"
              placeholder={t("workspace.searchPlaceholder")}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              aria-label={t("workspace.searchModels")}
              role="combobox"
              aria-expanded
              aria-autocomplete="list"
              aria-controls={listId}
              aria-activedescendant={activeModel ? optionId(activeModel) : undefined}
              autoFocus
              spellCheck={false}
              onKeyDown={(e) => {
                if (ordered.length === 0) return;
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  setActive((i) => cycleIndex(i, 1, ordered.length));
                } else if (e.key === "ArrowUp") {
                  e.preventDefault();
                  setActive((i) => cycleIndex(i, -1, ordered.length));
                } else if (e.key === "Home" && (e.ctrlKey || search === "")) {
                  // With text in the box, plain Home and End keep moving the caret.
                  e.preventDefault();
                  setActive(0);
                } else if (e.key === "End" && (e.ctrlKey || search === "")) {
                  e.preventDefault();
                  setActive(ordered.length - 1);
                } else if (e.key === "PageDown") {
                  e.preventDefault();
                  setActive((i) => Math.min(ordered.length - 1, i + 8));
                } else if (e.key === "PageUp") {
                  e.preventDefault();
                  setActive((i) => Math.max(0, i - 8));
                } else if (e.key === "Enter") {
                  e.preventDefault();
                  choose(activeModel);
                }
              }}
            />
          </div>
          {selectable.length === 0 && (
            <div className="model-picker-empty">
              <p>{t("workspace.noUsable")}</p>
              <p className="muted">
                {rich(t("workspace.connectHint"), { accounts: accountsLink, models: modelsLink })}
              </p>
            </div>
          )}
          {selectable.length > 0 && groups.length === 0 && (
            <div className="model-picker-empty muted">{t("workspace.noMatch", { search })}</div>
          )}
          <div className="model-picker-list" id={listId} role="listbox" aria-label={t("workspace.models")} ref={listRef} hidden={groups.length === 0}>
            {groups.map((g) => (
              <div key={g.accountId} role="group" aria-label={`${g.accountName}, ${g.providerName}`}>
                <div className="model-picker-group" aria-hidden>
                  <span className="truncate">{g.accountName}</span>
                  <span className="faint">{g.providerName}</span>
                </div>
                {g.models.map((m) => {
                  const chosen = isSelected(m);
                  const isActive = m === activeModel;
                  return (
                    <div
                      key={m.info.model_id}
                      id={optionId(m)}
                      role="option"
                      aria-selected={chosen}
                      data-active={isActive || undefined}
                      className={cx("model-option", chosen && "is-selected", isActive && "is-active")}
                      onMouseDown={(e) => e.preventDefault()}
                      onMouseMove={() => !isActive && setActive(ordered.indexOf(m))}
                      onClick={() => choose(m)}
                    >
                      <Check size={13} aria-hidden className="model-option-check" />
                      <span className="truncate model-option-name">{m.info.display_name}</span>
                      <span className="faint num model-option-meta">
                        {m.info.context_window != null ? `${t("workspace.ctx", { context: formatContext(m.info.context_window) })} · ` : ""}
                        {m.info.pricing ? formatPricing(m.info.pricing) : t("workspace.priceUnknown")}
                      </span>
                    </div>
                  );
                })}
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
