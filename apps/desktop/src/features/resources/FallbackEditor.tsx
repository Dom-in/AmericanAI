import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ArrowDown, ArrowUp, GripVertical, Plus, RotateCcw, Save, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { Disclosure } from "@/components/Disclosure";
import { Button, IconButton, Panel, Switch, cx } from "@/components/ui";
import type { AccountResource, FallbackEntry, SampleTask } from "@/lib/api-resources";
import { resourcesApi } from "@/lib/api-resources";
import { queryKeys } from "@/lib/events";
import { useRoutingPreview } from "@/lib/queries";
import { addableEntries, describeOrder, entryKey, entryLabel, moveItem, sameOrder, stepNote } from "@/lib/resources";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/**
 * The owner's default fallback order: drag (or use the arrow buttons) to
 * reorder, add or remove entries, then save. The preview runs the runtime's
 * own model selection over the draft, so it shows what would really happen.
 */
export function FallbackEditor({ accounts, saved }: { accounts: AccountResource[]; saved: FallbackEntry[] }) {
  const client = useQueryClient();
  const [draft, setDraft] = useState<FallbackEntry[]>(saved);
  const [adding, setAdding] = useState("");
  const [drag, setDrag] = useState<{ from: number; over: number } | null>(null);
  const rows = useRef<(HTMLLIElement | null)[]>([]);
  const savedKey = saved.map(entryKey).join("|");

  // A save elsewhere (or this one) replaces the draft when nothing is being edited.
  const lastSaved = useRef(savedKey);
  useEffect(() => {
    if (lastSaved.current !== savedKey) {
      lastSaved.current = savedKey;
      setDraft(saved);
    }
  }, [saved, savedKey]);

  const dirty = !sameOrder(draft, saved);
  const addable = useMemo(() => addableEntries(accounts, draft), [accounts, draft]);

  const save = useMutation({
    mutationFn: (order: FallbackEntry[]) => resourcesApi.setFallbackOrder(order),
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.resources });
      toast("success", t("resources.fallbackSaved"), t("resources.fallbackSavedBody"));
    },
    onError: (e) => toast("error", t("resources.fallbackSaveFailed"), e.message),
  });

  const move = (from: number, to: number) => setDraft((d) => moveItem(d, from, to));

  const targetIndex = (clientY: number): number => {
    let index = 0;
    rows.current.forEach((row, i) => {
      if (!row) return;
      const box = row.getBoundingClientRect();
      if (clientY > box.top + box.height / 2) index = i;
    });
    return index;
  };

  const onPointerDown = (i: number) => (e: ReactPointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    setDrag({ from: i, over: i });
  };
  const onPointerMove = (e: ReactPointerEvent<HTMLButtonElement>) => {
    if (!drag) return;
    const over = targetIndex(e.clientY);
    if (over !== drag.over) setDrag({ ...drag, over });
  };
  const onPointerUp = () => {
    if (drag && drag.from !== drag.over) move(drag.from, drag.over);
    setDrag(null);
  };

  return (
    <Panel
      title={t("aiResources.orderTitle")}
      className="fallback-panel"
      actions={
        dirty ? (
          <>
            <Button size="sm" icon={RotateCcw} onClick={() => setDraft(saved)} disabled={save.isPending}>
              {t("resources.revert")}
            </Button>
            <Button size="sm" variant="primary" icon={Save} busy={save.isPending} onClick={() => save.mutate(draft)}>
              {t("resources.saveOrder")}
            </Button>
          </>
        ) : null
      }
    >
      <div className="fallback-body">
        <div>
          {draft.length === 0 ? (
            <p className="muted">{t("resources.noOrder")}</p>
          ) : (
            <ol className="fallback-list" aria-label={t("resources.orderLabel")}>
              {draft.map((e, i) => (
                <li
                  key={entryKey(e)}
                  ref={(el) => {
                    rows.current[i] = el;
                  }}
                  className={cx("fallback-row", drag?.from === i && "is-dragging", drag && drag.over === i && drag.from !== i && "is-target")}
                >
                  <button
                    type="button"
                    className="fallback-grip"
                    aria-label={t("resources.dragTo", { name: entryLabel(e, accounts) })}
                    title={t("resources.drag")}
                    onPointerDown={onPointerDown(i)}
                    onPointerMove={onPointerMove}
                    onPointerUp={onPointerUp}
                    onPointerCancel={() => setDrag(null)}
                  >
                    <GripVertical size={14} aria-hidden />
                  </button>
                  <span className="fallback-pos num">{i + 1}</span>
                  <span className="truncate">{entryLabel(e, accounts)}</span>
                  <span className="fallback-actions">
                    <IconButton icon={ArrowUp} label={t("resources.moveUp")} disabled={i === 0} onClick={() => move(i, i - 1)} />
                    <IconButton icon={ArrowDown} label={t("resources.moveDown")} disabled={i === draft.length - 1} onClick={() => move(i, i + 1)} />
                    <IconButton icon={X} label={t("resources.removeFromOrder")} onClick={() => setDraft((d) => d.filter((_, j) => j !== i))} />
                  </span>
                </li>
              ))}
            </ol>
          )}

          <div className="fallback-add">
            <select className="select" aria-label={t("resources.toAdd")} value={adding} onChange={(e) => setAdding(e.target.value)} disabled={addable.length === 0}>
              <option value="">{addable.length === 0 ? t("resources.everythingListed") : t("resources.addPrompt")}</option>
              {addable.map((e) => (
                <option key={entryKey(e)} value={entryKey(e)}>
                  {entryLabel(e, accounts)}
                </option>
              ))}
            </select>
            <Button
              size="sm"
              icon={Plus}
              disabled={adding === ""}
              onClick={() => {
                const entry = addable.find((e) => entryKey(e) === adding);
                if (entry) setDraft((d) => [...d, entry]);
                setAdding("");
              }}
            >
              {t("resources.add")}
            </Button>
          </div>

          <p className="fallback-words">{describeOrder(draft, accounts)}</p>
          {dirty && <p className="faint">{t("resources.notSaved")}</p>}
        </div>

        <Disclosure inline title={t("aiResources.trySample")}>
          <RoutingPreviewPanel order={draft} />
        </Disclosure>
      </div>
    </Panel>
  );
}

function RoutingPreviewPanel({ order }: { order: FallbackEntry[] }) {
  const [kind, setKind] = useState("general");
  const [debouncedKind, setDebouncedKind] = useState("general");
  const [tools, setTools] = useState(true);
  const [vision, setVision] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setDebouncedKind(kind), 300);
    return () => window.clearTimeout(timer);
  }, [kind]);
  const sample = useMemo<SampleTask>(() => ({ task_kind: debouncedKind.trim() || null, tools, vision }), [debouncedKind, tools, vision]);
  const preview = useRoutingPreview(order, sample);
  const p = preview.data;

  return (
    <section className="preview" aria-label={t("resources.routingPreview")}>
      <h3>{t("resources.previewSample")}</h3>
      <div className="preview-controls">
        <label className="preview-kind">
          <span className="field-label">{t("resources.kindOfWork")}</span>
          <input className="input" value={kind} onChange={(e) => setKind(e.target.value)} spellCheck={false} placeholder="general" /* i18n-ignore: a task kind id, not text */ />
        </label>
        <Switch checked={tools} onChange={setTools} label={t("resources.usesTools")} />
        <Switch checked={vision} onChange={setVision} label={t("resources.readsImages")} />
      </div>
      {preview.error ? (
        <p className="tone-danger">{t("resources.previewFailed", { error: preview.error.message })}</p>
      ) : !p ? (
        <p className="faint">{t("resources.workingOut")}</p>
      ) : p.steps.length === 0 ? (
        <p className="tone-warn">{t("resources.noModelNow")} {p.summary}</p>
      ) : (
        <>
          <ol className="preview-steps">
            {p.steps.map((s, i) => (
              <li key={`${s.account_id}:${s.model_id}`}>
                <span className="num faint">{i === 0 ? t("resources.startsOn") : t("resources.then")}</span>
                <span className="truncate">
                  <strong>{s.account_name}</strong> <span className="mono">{s.model_id}</span>
                </span>
                <span className="faint">{stepNote(s)}</span>
              </li>
            ))}
          </ol>
          {p.more > 0 && <p className="faint">{t("resources.moreModels", { count: p.more })}</p>}
          <p className="faint">{p.summary}</p>
        </>
      )}
      {p && p.exclusions.length > 0 && (
        <details className="preview-excluded">
          <summary>
            {t("resources.cannotTake", { count: p.exclusions.length })}
          </summary>
          <ul>
            {p.exclusions.map((x) => (
              <li key={`${x.account_name}:${x.model_id}`}>
                <span>{x.account_name || t("resources.removedAccount")}</span> <span className="mono">{x.model_id}</span>: <span className="muted">{x.reason}</span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </section>
  );
}
