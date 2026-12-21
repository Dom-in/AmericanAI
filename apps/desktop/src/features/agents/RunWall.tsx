import { useQuery } from "@tanstack/react-query";
import { LayoutGrid, X } from "lucide-react";
import { useLayoutEffect, useState, type ReactNode } from "react";
import { Link } from "react-router";
import { AgentStatusMark, Avatar } from "@/components/work";
import { Badge, Button, EmptyState, ErrorState, Skeleton } from "@/components/ui";
import { RUN_WALL_KEY, WALL_WINDOW_AFTER, needsYou, runWallApi, tilesInRow, toggleCompare, type WallTile } from "@/lib/api-run-wall";
import { formatRelative } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { useRun } from "@/lib/queries";
import { useWindowedList } from "@/lib/useWindowedList";
import { SpendChip } from "@/features/tasks/TaskCost";
import { RunTranscript } from "./RunTranscript";
import "./run-wall.css";
import { taskTitle } from "@/lib/backendText";

/** Files listed on a tile before "and N more". */
const FILES_SHOWN = 3;

/**
 * One tile per unfinished run. It refreshes when run events arrive (its query
 * lives under "work"), so it never polls. Shows the step and the last recorded
 * action, never a progress percentage.
 */
export function RunWall() {
  const tiles = useQuery({ queryKey: RUN_WALL_KEY, queryFn: runWallApi.tiles });
  const [compare, setCompare] = useState<string[]>([]);

  if (tiles.error) return <ErrorState error={tiles.error} title={t("runWall.loadFailed")} onRetry={() => void tiles.refetch()} />;
  if (tiles.isPending)
    return (
      <div className="panel">
        <Skeleton lines={4} />
      </div>
    );
  const list = tiles.data;
  if (list.length === 0)
    return (
      <div className="panel">
        <EmptyState icon={LayoutGrid} title={t("runWall.empty")} />
      </div>
    );
  const live = compare.filter((id) => list.some((x) => x.run.id === id));
  return (
    <>
      <p className="muted run-wall-hint">{t("runWall.compareHint")}</p>
      <TileGrid tiles={list}>
        {(tile) => <Tile tile={tile} selected={live.includes(tile.run.id)} onCompare={() => setCompare((s) => toggleCompare(s, tile.run.id))} />}
      </TileGrid>
      {live.length > 0 && (
        <div className="run-compare">
          {live.map((id) => (
            <ComparePane key={id} runId={id} onClose={() => setCompare((s) => s.filter((x) => x !== id))} />
          ))}
        </div>
      )}
    </>
  );
}

/**
 * The grid of tiles. Past WALL_WINDOW_AFTER tiles only the rows near the screen are
 * rendered; gaps of their height stand in for the rest. Each item says its place in
 * the whole wall, so a screen reader still hears the real count.
 */
function TileGrid({ tiles, children }: { tiles: WallTile[]; children: (tile: WallTile) => ReactNode }) {
  const [columns, setColumns] = useState(1);
  const { ref, slots, focusProps } = useWindowedList<HTMLUListElement>({
    count: Math.ceil(tiles.length / columns),
    estimatedRowHeight: 280,
    overscan: 2,
    threshold: tiles.length > WALL_WINDOW_AFTER ? 0 : Number.POSITIVE_INFINITY,
  });
  // The stylesheet decides how many columns fit; read what it made.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const measure = () => setColumns(Math.max(1, getComputedStyle(el).gridTemplateColumns.split(" ").length));
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [ref]);
  return (
    <ul className="run-wall" ref={ref} {...focusProps}>
      {slots.flatMap((slot) =>
        slot.kind === "gap"
          ? [<li key={slot.key} className="run-wall-gap" aria-hidden="true" style={{ height: slot.size }} />]
          : tilesInRow(tiles, slot.index, columns).map((tile, i) => (
              <li key={tile.run.id} className="run-wall-cell" data-index={slot.index} aria-setsize={tiles.length} aria-posinset={slot.index * columns + i + 1}>
                {children(tile)}
              </li>
            )),
      )}
    </ul>
  );
}

function Tile({ tile, selected, onCompare }: { tile: WallTile; selected: boolean; onCompare: () => void }) {
  const r = tile.run;
  const call = tile.last_call;
  const more = tile.files_total - Math.min(FILES_SHOWN, tile.files_touched.length);
  return (
    <div className={selected ? "run-tile is-selected" : "run-tile"}>
      <div className="run-tile-head">
        <Avatar id={r.employee_id} name={r.employee_name} size="sm" />
        <div className="run-tile-who">
          <span className="run-tile-name">
            <Link to={`/employees/${r.employee_id}`} className="strong-link truncate">
              {r.employee_name}
            </Link>
            {tile.company_name && <span className="faint truncate">{tile.company_name}</span>}
          </span>
          {r.task_id ? (
            <Link to={`/tasks/${r.task_id}`} className="link-btn truncate">
              {taskTitle(r.task_title) ?? t("runWall.task")}
            </Link>
          ) : (
            <span className="muted">{t("runWall.noTask")}</span>
          )}
        </div>
        {needsYou(tile) && (
          <Link to={r.question_id ? "/questions" : "/reviews"} className="run-tile-needs" title={r.question_id ? t("questions.needTitle", { name: r.employee_name }) : t("runWall.needsYouTitle")}>
            <Badge tone="warn">{t("runWall.needsYou")}</Badge>
          </Link>
        )}
      </div>
      <div className="run-tile-status">
        <AgentStatusMark status={r.status} />
        <span className="faint num">
          {t("runWall.step", { n: r.steps })} · {formatRelative(r.updated_at)}
        </span>
      </div>
      <dl className="run-tile-facts">
        <dt>{t("runWall.lastAction")}</dt>
        <dd>
          {call ? (
            <span className="truncate">
              <span className="mono">{call.tool}</span>
              {call.target && <span className="muted selectable"> {call.target}</span>}
            </span>
          ) : r.last_completed_action ? (
            <span className="muted truncate">{r.last_completed_action}</span>
          ) : (
            <span className="faint">{t("runWall.noAction")}</span>
          )}
        </dd>
        <dt>{t("runWall.files")}</dt>
        <dd>
          {tile.files_touched.length === 0 ? (
            <span className="faint">{t("runWall.noFiles")}</span>
          ) : (
            <ul className="plain-list">
              {tile.files_touched.slice(0, FILES_SHOWN).map((f) => (
                <li key={f} className="mono truncate selectable">
                  {f}
                </li>
              ))}
              {more > 0 && <li className="faint">{plural("runWall.moreFiles", more)}</li>}
            </ul>
          )}
        </dd>
        <dt>{t("runWall.spend")}</dt>
        <dd>{r.task_id ? <SpendChip taskId={r.task_id} /> : <span className="faint">{t("runWall.noTaskSpend")}</span>}</dd>
      </dl>
      <div className="row-actions">
        <Link to={`/agents/${r.id}`} className="link-btn">
          {t("runWall.open")}
        </Link>
        <Button size="sm" variant="ghost" onClick={onCompare} aria-pressed={selected}>
          {selected ? t("runWall.uncompare") : t("runWall.compare")}
        </Button>
      </div>
    </div>
  );
}

function ComparePane({ runId, onClose }: { runId: string; onClose: () => void }) {
  const run = useRun(runId);
  const d = run.data;
  return (
    <section className="run-compare-pane" aria-label={d ? t("runWall.paneTitle", { employee: d.run.employee_name, task: taskTitle(d.run.task_title) ?? t("runWall.noTask") }) : t("runWall.loading")}>
      <div className="run-compare-head">
        <h2 className="run-compare-title truncate">
          {d ? t("runWall.paneTitle", { employee: d.run.employee_name, task: taskTitle(d.run.task_title) ?? t("runWall.noTask") }) : t("runWall.loading")}
        </h2>
        <Button size="sm" variant="ghost" icon={X} onClick={onClose} aria-label={t("runWall.closePane")}>
          {t("runWall.close")}
        </Button>
      </div>
      {run.error && <ErrorState error={run.error} title={t("runWall.runLoadFailed")} onRetry={() => void run.refetch()} />}
      {run.isPending && (
        <div className="panel">
          <Skeleton lines={6} />
        </div>
      )}
      {d && <RunTranscript detail={d} />}
    </section>
  );
}
