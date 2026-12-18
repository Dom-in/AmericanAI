/** Small pieces shared by the Repositories screen's parts. */
import { useCallback, useEffect, useId, useState, type ReactNode } from "react";
import { Badge, ErrorState, Skeleton, cx } from "@/components/ui";
import { ciBadge, derivedFrom } from "./logic";
import type { CiState, SourceRef } from "./types";
import { useT } from "@/lib/i18n";

export type Load<T> = { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; data: T };

/**
 * Runs `fetch` when `key` changes and on `reload()`. A reload keeps the data
 * already shown until the answer arrives (no flash back to loading).
 */
export function useAdapterLoad<T>(fetch: () => Promise<T>, key: string): { load: Load<T>; reload: () => void; set: (data: T) => void; update: (fn: (data: T) => T) => void } {
  const [load, setLoad] = useState<Load<T>>({ status: "loading" });
  const [tick, setTick] = useState(0);
  const [loadedKey, setLoadedKey] = useState(key);
  if (loadedKey !== key) {
    setLoadedKey(key);
    setLoad({ status: "loading" });
  }
  useEffect(() => {
    let live = true;
    fetch().then(
      (data) => {
        if (live) setLoad({ status: "ready", data });
      },
      (error: unknown) => {
        if (live) setLoad({ status: "error", error });
      },
    );
    return () => {
      live = false;
    };
    // `fetch` is re-created by callers on every render; `key` and `tick` decide when to run.
  }, [key, tick]);
  const reload = useCallback(() => setTick((n) => n + 1), []);
  const set = useCallback((data: T) => setLoad({ status: "ready", data }), []);
  /** Change the data shown, if any (later answers are applied to the latest data). */
  const update = useCallback((fn: (data: T) => T) => setLoad((prev) => (prev.status === "ready" ? { status: "ready", data: fn(prev.data) } : prev)), []);
  return { load, reload, set, update };
}

/** Loading and error states for a `Load`; renders `children` only once data is in. */
export function Loaded<T>({ load, title, onRetry, lines = 3, children }: { load: Load<T>; title: string; onRetry: () => void; lines?: number; children: (data: T) => ReactNode }) {
  if (load.status === "loading") return <Skeleton lines={lines} />;
  if (load.status === "error") return <ErrorState error={load.error} title={title} onRetry={onRetry} compact />;
  return <>{children(load.data)}</>;
}

/**
 * A labelled native checkbox. `reason` says why it cannot be changed; it is shown as text
 * and tied to the box, never only as a tooltip.
 */
export function Checkbox({ checked, onChange, label, disabled, reason, hideLabel }: { checked: boolean; onChange: (checked: boolean) => void; label: string; disabled?: boolean; reason?: string | null | undefined; hideLabel?: boolean }) {
  const reasonId = useId();
  return (
    <>
      <label className={cx("rp-check", disabled && "is-disabled")}>
        <input type="checkbox" checked={checked} disabled={disabled} aria-describedby={reason ? reasonId : undefined} onChange={(e) => onChange(e.currentTarget.checked)} />
        <span className={hideLabel ? "sr-only" : undefined}>{label}</span>
      </label>
      {reason && (
        <span className="rp-reason" id={reasonId}>
          {reason}
        </span>
      )}
    </>
  );
}

/** "derived from file:line", for facts read from the repository. */
export function DerivedFrom({ sources }: { sources: readonly SourceRef[] }) {
  const t = useT();
  if (sources.length === 0) return <span className="rp-derived">{t("repositories.addedByYou")}</span>;
  return (
    <span className="rp-derived">
      {sources.map((s, i) => (
        <span key={`${s.file}:${s.line}:${i}`} className="mono">
          {derivedFrom(s)}
        </span>
      ))}
    </span>
  );
}

export function CiBadgeMark({ state }: { state: CiState | null | undefined }) {
  useT();
  const b = ciBadge(state);
  return (
    <span className={cx("rp-ci", `rp-ci-${b.kind}`)}>
      <Badge tone={b.tone} title={b.title}>
        {b.label}
      </Badge>
    </span>
  );
}

/** Branch names are repository data: always shown as plain monospace text. */
export function BranchName({ name }: { name: string }) {
  return <span className="mono rp-branch">{name}</span>;
}
