import { Check, ChevronDown, Search } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { Link } from "react-router";
import { Badge, cx } from "@/components/ui";
import type { ModelEntry } from "@/lib/api";
import { formatContext, formatPricing } from "@/lib/format";
import { DEFAULT_MODEL_FILTER, filterModels, groupByAccount, isSelectable, modelKey } from "@/lib/models";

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
  const [open, setOpen] = useState(false);
  const [search, setSearch] = useState("");
  const rootRef = useRef<HTMLDivElement>(null);
  const selectable = useMemo(() => models.filter(isSelectable), [models]);
  const groups = useMemo(() => groupByAccount(filterModels(selectable, { ...DEFAULT_MODEL_FILTER, search })), [selectable, search]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("mousedown", onDown);
    return () => window.removeEventListener("mousedown", onDown);
  }, [open]);

  const close = () => {
    setOpen(false);
    setSearch("");
  };

  return (
    <div
      className="model-picker"
      ref={rootRef}
      onKeyDown={(e) => {
        if (e.key === "Escape" && open) {
          e.stopPropagation();
          close();
        }
      }}
    >
      <button type="button" className={cx("model-picker-btn", !selected && "is-unset")} aria-haspopup="listbox" aria-expanded={open} disabled={disabled} onClick={() => setOpen((o) => !o)} title="Model used for the next message. Change it at any time.">
        {selected ? (
          <>
            <span className="truncate">{selected.info.display_name}</span>
            <span className="faint truncate">{selected.account_name}</span>
            {selected.provider === "mock" && <Badge tone="warn">Mock</Badge>}
          </>
        ) : (
          <span className="truncate">{staleLabel ? `${staleLabel} is unavailable. Choose a model` : "Choose a model"}</span>
        )}
        <ChevronDown size={14} aria-hidden />
      </button>
      {open && (
        <div className="model-picker-pop">
          <div className="search">
            <Search size={14} aria-hidden />
            <input className="input" placeholder="Search models and accounts" value={search} onChange={(e) => setSearch(e.target.value)} aria-label="Search models" autoFocus />
          </div>
          <div className="model-picker-list" role="listbox" aria-label="Model">
            {selectable.length === 0 && (
              <div className="model-picker-empty">
                <p>No usable models.</p>
                <p className="muted">
                  Connect an account in <Link to="/accounts">AI Accounts</Link>, or run discovery in <Link to="/models">AI Models</Link>.
                </p>
              </div>
            )}
            {selectable.length > 0 && groups.length === 0 && <div className="model-picker-empty muted">No model matches “{search}”.</div>}
            {groups.map((g) => (
              <div key={g.accountId} role="group" aria-label={g.accountName}>
                <div className="model-picker-group">
                  <span className="truncate">{g.accountName}</span>
                  <span className="faint">{g.providerName}</span>
                </div>
                {g.models.map((m) => {
                  const isSelected = selected != null && modelKey(selected.account_id, selected.info.model_id) === modelKey(m.account_id, m.info.model_id);
                  return (
                    <button
                      key={m.info.model_id}
                      type="button"
                      role="option"
                      aria-selected={isSelected}
                      className={cx("model-option", isSelected && "is-selected")}
                      onClick={() => {
                        onSelect(m);
                        close();
                      }}
                    >
                      <Check size={13} aria-hidden className="model-option-check" />
                      <span className="truncate model-option-name">{m.info.display_name}</span>
                      <span className="faint num model-option-meta">
                        {m.info.context_window != null ? `${formatContext(m.info.context_window)} ctx · ` : ""}
                        {m.info.pricing ? formatPricing(m.info.pricing) : "price unknown"}
                      </span>
                    </button>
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
