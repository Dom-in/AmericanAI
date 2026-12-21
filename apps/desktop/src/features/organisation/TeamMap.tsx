import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Maximize2, Play, Square, ZoomIn, ZoomOut } from "lucide-react";
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { useNavigate } from "react-router";
import { Bird } from "@/components/avatar";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, ErrorState, IconButton, Panel, cx } from "@/components/ui";
import type { EmployeeRow, OrgView } from "@/lib/api";
import { teamApi } from "@/lib/api-team";
import { queryKeys } from "@/lib/events";
import { useCompanyWorkState } from "@/lib/queries";
import { MAP_GROUP, MAP_GROUPS, MAP_NODE_R, clampZoom, layoutTeamMap, mapGroup, statusWord, type MapGroup } from "@/lib/teammap";
import { toast } from "@/lib/toast";
import { initials } from "@/lib/work";
import { t } from "@/lib/i18n";
import { backendLine, taskTitle } from "@/lib/backendText";

/** The company drawn around its lead: who is doing what, live. */
export function TeamMap({ org }: { org: OrgView }) {
  const companyId = org.chart.company_id;
  const rows = useMemo(() => new Map(org.employees.map((r) => [r.employee.id, r])), [org.employees]);
  const layout = useMemo(() => layoutTeamMap(org.chart.roots), [org.chart.roots]);
  const groups = useMemo(() => new Map(org.employees.map((r) => [r.employee.id, mapGroup(r)])), [org.employees]);
  const anyoneWorking = [...groups.values()].some((g) => g === "working");

  return (
    <Panel title={`${org.chart.company_name} · ${t("org.nPeople", { count: org.chart.headcount })}`} actions={<CompanyWorkControls companyId={companyId} companyName={org.chart.company_name} />} flush>
      <MapCanvas layout={layout} rows={rows} groups={groups} companyName={org.chart.company_name} />
      {!anyoneWorking && <p className="tm-hint">{t("org.mapNobodyWorking")}</p>}
    </Panel>
  );
}

// ---- start / stop --------------------------------------------------------------

function CompanyWorkControls({ companyId, companyName }: { companyId: string; companyName: string }) {
  const client = useQueryClient();
  const state = useCompanyWorkState(companyId);
  const [confirmStop, setConfirmStop] = useState(false);
  const refresh = () => {
    void client.invalidateQueries({ queryKey: queryKeys.work });
    void client.invalidateQueries({ queryKey: queryKeys.tasks });
    void client.invalidateQueries({ queryKey: queryKeys.org });
  };
  const start = useMutation({
    mutationFn: () => teamApi.companyWorkStart(companyId),
    onSuccess: (report) => {
      refresh();
      const started = report.started.length;
      if (report.not_started.length === 0) toast(started > 0 ? "success" : "info", started > 0 ? t("org.startedTasks", { count: started }) : t("org.workCanStart"), started > 0 ? undefined : t("org.noTaskReady"));
      else
        toast(
          "info",
          `${t("org.startedTasks", { count: started })}, ${t("org.notStarted", { n: report.not_started.length })}`,
          report.not_started
            .slice(0, 3)
            .map((n) => `${taskTitle(n.title)}: ${backendLine(n.reason)}`)
            .join("\n"),
        );
    },
    onError: (e) => toast("error", t("org.workStartFailed"), e.message),
  });
  const stop = useMutation({
    mutationFn: () => teamApi.companyWorkStop(companyId),
    onSuccess: () => {
      refresh();
      setConfirmStop(false);
      toast("success", t("org.workStopping", { name: companyName }), t("org.workStoppingDetail"));
    },
    onError: (e) => toast("error", t("org.workStopFailed"), e.message),
  });
  const s = state.data;

  return (
    <>
      {state.error && <ErrorState compact error={state.error} title={t("org.workStateUnavailable")} onRetry={() => void state.refetch()} />}
      {s?.paused && <Badge tone="warn">{t("app.stopped")}</Badge>}
      {s && !s.paused && <span className="faint num">{s.running > 0 ? t("org.tasksRunning", { count: s.running }) : t("org.nothingRunning")}</span>}
      <Button size="sm" variant="primary" icon={Play} busy={start.isPending} onClick={() => start.mutate()}>
        {t("org.start")}
      </Button>
      <Button size="sm" icon={Square} why={s?.paused === true && s.running === 0 && t("whyOff.notRunning")} disabled={!s} onClick={() => setConfirmStop(true)}>
        {t("app.stop")}
      </Button>
      <ConfirmDialog open={confirmStop} onClose={() => setConfirmStop(false)} onConfirm={() => stop.mutate()} busy={stop.isPending} danger title={t("org.stopAllTitle", { name: companyName })} confirmLabel={t("org.stopWork")}>
        <p>{t("org.stopAllBody1")}</p>
        <p>{t("org.stopAllBody2")}</p>
      </ConfirmDialog>
    </>
  );
}

// ---- canvas --------------------------------------------------------------------

interface View {
  cx: number;
  cy: number;
  k: number;
}

function MapCanvas({ layout, rows, groups, companyName }: { layout: ReturnType<typeof layoutTeamMap>; rows: Map<string, EmployeeRow>; groups: Map<string, MapGroup>; companyName: string }) {
  const navigate = useNavigate();
  const b = layout.bounds;
  const fit = useMemo<View>(() => ({ cx: b.x + b.width / 2, cy: b.y + b.height / 2, k: 1 }), [b.x, b.y, b.width, b.height]);
  const [view, setView] = useState<View>(fit);
  useEffect(() => setView(fit), [fit]);
  const box = useRef<HTMLDivElement>(null);
  const hintId = useId();
  const drag = useRef<{ x: number; y: number; moved: number; view: View } | null>(null);

  const w = b.width / view.k;
  const h = b.height / view.k;
  // Map units per screen pixel with preserveAspectRatio "meet".
  const unitsPerPx = () => {
    const el = box.current;
    if (!el || el.clientWidth === 0 || el.clientHeight === 0) return 1;
    return 1 / Math.min(el.clientWidth / w, el.clientHeight / h);
  };
  const zoom = (factor: number) => setView((v) => ({ ...v, k: clampZoom(v.k * factor) }));

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      setView((v) => ({ ...v, k: clampZoom(v.k * Math.exp(-e.deltaY * 0.0015)) }));
    };
    el.addEventListener("wheel", onWheel, { passive: false });
    return () => el.removeEventListener("wheel", onWheel);
  }, []);

  const onPointerDown = (e: PointerEvent) => {
    if (e.button !== 0) return;
    drag.current = { x: e.clientX, y: e.clientY, moved: 0, view };
  };
  const onPointerMove = (e: PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.x;
    const dy = e.clientY - d.y;
    d.moved = Math.max(d.moved, Math.hypot(dx, dy));
    if (d.moved < 4) return;
    if (!box.current?.hasPointerCapture(e.pointerId)) box.current?.setPointerCapture(e.pointerId);
    const u = unitsPerPx();
    setView({ ...d.view, cx: d.view.cx - dx * u, cy: d.view.cy - dy * u });
  };
  const onPointerUp = (e: PointerEvent) => {
    if (box.current?.hasPointerCapture(e.pointerId)) box.current.releasePointerCapture(e.pointerId);
    // Keep the record until the click that follows has been seen.
    setTimeout(() => (drag.current = null));
  };
  const open = (id: string) => {
    if ((drag.current?.moved ?? 0) >= 4) return;
    navigate(`/employees/${id}`);
  };
  const onKey = (id: string) => (e: KeyboardEvent) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      navigate(`/employees/${id}`);
    }
  };
  // Tabbing to a person outside the visible part of the map brings them into view (WCAG 2.4.11).
  const reveal = (x: number, y: number) =>
    setView((v) => {
      const margin = MAP_NODE_R + 50;
      const inside = Math.abs(x - v.cx) <= b.width / v.k / 2 - margin && Math.abs(y - v.cy) <= b.height / v.k / 2 - margin;
      return inside ? v : { ...v, cx: x, cy: y };
    });
  const onCanvasKey = (e: KeyboardEvent) => {
    const step = 40 * unitsPerPx();
    const moves: Record<string, [number, number]> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] };
    const m = moves[e.key];
    if (m && e.target === e.currentTarget) {
      e.preventDefault();
      setView((v) => ({ ...v, cx: v.cx + m[0], cy: v.cy + m[1] }));
    } else if (e.key === "+" || e.key === "=") zoom(1.2);
    else if (e.key === "-") zoom(1 / 1.2);
  };

  return (
    <div className="tm-wrap">
      <div
        ref={box}
        className="tm-canvas"
        tabIndex={0}
        role="group"
        aria-label={t("org.teamMap")}
        aria-describedby={hintId}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onKeyDown={onCanvasKey}
      >
        <svg className="tm-svg" viewBox={`${view.cx - w / 2} ${view.cy - h / 2} ${w} ${h}`} preserveAspectRatio="xMidYMid meet">
          <g className="tm-lines">
            {layout.edges.map((e, i) => (
              <line key={i} x1={e.from.x} y1={e.from.y} x2={e.to.x} y2={e.to.y} />
            ))}
          </g>
          <g className="tm-owner" transform={`translate(${layout.owner.x} ${layout.owner.y})`}>
            <circle r={MAP_NODE_R} className="tm-owner-face" />
            <text className="tm-initials" dy="0.35em">
              {t("tasks.actorYou")}
            </text>
            <text className="tm-name" y={MAP_NODE_R + 18}>
              {t("org.owner")}
            </text>
          </g>
          {layout.centre.id === null && (
            <g transform="translate(0 0)">
              <circle r={MAP_NODE_R} className="tm-owner-face" />
              <text className="tm-initials" dy="0.35em">
                {initials(companyName)}
              </text>
              <text className="tm-name" y={MAP_NODE_R + 18}>
                {short(companyName)}
              </text>
            </g>
          )}
          {layout.nodes.map((n) => {
            const row = rows.get(n.id);
            if (!row) return null;
            return <MapPerson key={n.id} x={n.x} y={n.y} row={row} group={groups.get(n.id) ?? "ready"} onOpen={() => open(n.id)} onKey={onKey(n.id)} onFocus={() => reveal(n.x, n.y)} />;
          })}
        </svg>
        <ul className="tm-legend" aria-label={t("org.statusColours")}>
          {MAP_GROUPS.map((g) => (
            <li key={g} title={MAP_GROUP[g].meaning}>
              <span className={cx("tm-dot", `tm-dot-${g}`)} aria-hidden />
              {MAP_GROUP[g].label}
              <span className="sr-only">: {MAP_GROUP[g].meaning}</span>
            </li>
          ))}
        </ul>
        <div className="tm-zoom">
          <IconButton icon={ZoomIn} label={t("org.zoomIn")} onClick={() => zoom(1.25)} />
          <IconButton icon={ZoomOut} label={t("org.zoomOut")} onClick={() => zoom(1 / 1.25)} />
          <IconButton icon={Maximize2} label={t("org.showEveryone")} onClick={() => setView(fit)} />
        </div>
      </div>
      <p className="tm-keys faint" id={hintId}>
        {t("org.mapKeys")}
      </p>
    </div>
  );
}

function short(text: string, max = 18): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

function MapPerson({ x, y, row, group, onOpen, onKey, onFocus }: { x: number; y: number; row: EmployeeRow; group: MapGroup; onOpen: () => void; onKey: (e: KeyboardEvent) => void; onFocus: () => void }) {
  const e = row.employee;
  const word = statusWord(row);
  const model = row.run?.current_model?.model_id ?? null;
  const r = MAP_NODE_R;
  const label = [e.name, e.title, word, model && t("org.modelX", { model }), row.open_tasks > 0 && t("org.nOpenTasks", { count: row.open_tasks })].filter(Boolean).join(", ");
  return (
    <g className={cx("tm-node", group === "off" && "is-off")} transform={`translate(${x} ${y})`} role="link" tabIndex={0} aria-label={label} onClick={onOpen} onKeyDown={onKey} onFocus={onFocus}>
      <title>{label}</title>
      <circle r={r + 5} className={cx("tm-ring", `tm-ring-${group}`)} />
      <svg x={-r} y={-r} width={r * 2} height={r * 2} viewBox="0 0 64 64" aria-hidden>
        <Bird id={e.id} />
      </svg>
      {row.open_tasks > 0 && (
        <g className="tm-badge" transform={`translate(${r * 0.8} ${-r * 0.8})`}>
          <circle r={9} />
          <text dy="0.35em">{row.open_tasks > 99 ? "99+" : row.open_tasks}</text>
        </g>
      )}
      <text className="tm-name" y={r + 18}>
        {short(e.name)}
      </text>
      <text className={cx("tm-status", `tm-status-${group}`)} y={r + 33}>
        {short(word, 22)}
      </text>
      {model && (
        <text className="tm-model" y={r + 47}>
          {short(model, 22)}
        </text>
      )}
    </g>
  );
}
