/**
 * The team map: who is doing what, drawn around the company's lead. Pure
 * functions, unit tested: the five-colour status grouping and the radial layout.
 */
import type { AgentStatus, EmployeeRow, EmploymentStatus, OrgNode } from "./api";
import { AGENT_STATUS, EMPLOYMENT } from "./work";
import { localizeTable } from "@/lib/i18n";

/** The five colours of the map. The status word under each node keeps the exact status. */
export type MapGroup = "working" | "needs_you" | "ready" | "error" | "off";

export const MAP_GROUPS: readonly MapGroup[] = ["working", "needs_you", "ready", "error", "off"];

export const MAP_GROUP: Record<MapGroup, { label: string; meaning: string }> = {
  working: { label: "Working", meaning: "A run is moving: planning, doing, checking or handing over." },
  needs_you: { label: "Waiting for your OK", meaning: "Paused or asking for your approval; continues when you decide." },
  ready: { label: "Ready", meaning: "No work in hand, or the last run finished." },
  error: { label: "Error", meaning: "Blocked or failed; needs a decision or a fix." },
  off: { label: "Off", meaning: "Suspended, offline, on a break or retired." },
};
localizeTable(MAP_GROUP, "lib.mapGroup", ["label", "meaning"]);

const RUN_GROUP: Record<AgentStatus, MapGroup> = {
  idle: "ready",
  available: "ready",
  completed: "ready",
  planning: "working",
  researching: "working",
  working: "working",
  coding: "working",
  testing: "working",
  reviewing: "working",
  waiting_for_agent: "working",
  waiting_for_resources: "working",
  switching_model: "working",
  recovering: "working",
  waiting_for_approval: "needs_you",
  paused: "needs_you",
  blocked: "error",
  failed: "error",
};

const OFF: ReadonlySet<EmploymentStatus> = new Set(["on_break", "suspended", "offline", "retired"]);

/** The colour group of one employee: their run's status, or their employment status without one. */
export function mapGroup(row: Pick<EmployeeRow, "employee" | "run">): MapGroup {
  if (row.run) return RUN_GROUP[row.run.status];
  return OFF.has(row.employee.status) ? "off" : "ready";
}

/** The word under a node: the run's status, "Idle" without one, the employment status when off. */
export function statusWord(row: Pick<EmployeeRow, "employee" | "run">): string {
  if (row.run) return AGENT_STATUS[row.run.status].label;
  return OFF.has(row.employee.status) ? EMPLOYMENT[row.employee.status].label : AGENT_STATUS.idle.label;
}

// ---- layout ---------------------------------------------------------------------

/** Space each node needs along its ring, and between rings, in map units. */
export const MAP_SPACING = 140;
export const MAP_RING = 170;
/** Room for the name, status word and model under a node. */
export const MAP_NODE_R = 24;
const LABEL_HALF_W = 72;
const LABEL_BELOW = 76;
const OWNER_GAP = 110;
/** The wedge left free at the top, where the owner's line comes down. */
const TOP_GAP = Math.PI / 3;

export interface MapPoint {
  x: number;
  y: number;
}

export interface MapNode extends MapPoint {
  id: string;
  depth: number;
}

export interface MapLayout {
  /** The lead in the middle, or a company hub when several people report to nobody. */
  centre: MapPoint & { id: string | null };
  owner: MapPoint;
  nodes: MapNode[];
  edges: { from: MapPoint; to: MapPoint }[];
  bounds: { x: number; y: number; width: number; height: number };
}

function leaves(node: OrgNode, memo: Map<string, number>): number {
  const n = node.reports.length === 0 ? 1 : node.reports.reduce((sum, r) => sum + leaves(r, memo), 0);
  memo.set(node.employee.id, n);
  return n;
}

/**
 * Place the organisation on rings around its lead. Each subtree gets a slice
 * of the circle in proportion to its size, so a department stays together;
 * each ring is pushed out until neighbours on it are at least `MAP_SPACING`
 * apart. The owner sits above, in the free wedge at the top.
 */
export function layoutTeamMap(roots: readonly OrgNode[]): MapLayout {
  const memo = new Map<string, number>();
  const single = roots.length === 1 ? roots[0]! : null;
  const ring1 = single ? single.reports : roots;
  ring1.forEach((r) => leaves(r, memo));

  // Angles first, then radii per depth.
  const placed: { node: OrgNode; parent: string | null; depth: number; angle: number }[] = [];
  const assign = (list: readonly OrgNode[], parent: string | null, depth: number, from: number, to: number) => {
    const total = list.reduce((n, r) => n + (memo.get(r.employee.id) ?? 1), 0);
    let at = from;
    for (const node of list) {
      const share = ((to - from) * (memo.get(node.employee.id) ?? 1)) / total;
      placed.push({ node, parent, depth, angle: at + share / 2 });
      assign(node.reports, node.employee.id, depth + 1, at, at + share);
      at += share;
    }
  };
  const start = -Math.PI / 2 + TOP_GAP / 2;
  const end = start + 2 * Math.PI - TOP_GAP;
  assign(ring1, null, 1, start, end);

  const maxDepth = placed.reduce((d, p) => Math.max(d, p.depth), 0);
  const radius: number[] = [0];
  for (let depth = 1; depth <= maxDepth; depth++) {
    const angles = placed.filter((p) => p.depth === depth).map((p) => p.angle).sort((a, b) => a - b);
    let gap = Infinity;
    for (let i = 1; i < angles.length; i++) gap = Math.min(gap, angles[i]! - angles[i - 1]!);
    const needed = Number.isFinite(gap) && gap > 0 ? MAP_SPACING / gap : 0;
    radius.push(Math.max(radius[depth - 1]! + MAP_RING, needed));
  }

  const centre = { id: single ? single.employee.id : null, x: 0, y: 0 };
  const at = new Map<string, MapPoint>();
  const nodes: MapNode[] = [];
  if (single) nodes.push({ id: single.employee.id, x: 0, y: 0, depth: 0 });
  for (const p of placed) {
    const r = radius[p.depth]!;
    const point = { x: Math.round(r * Math.cos(p.angle)), y: Math.round(r * Math.sin(p.angle)) };
    at.set(p.node.employee.id, point);
    nodes.push({ id: p.node.employee.id, depth: p.depth, ...point });
  }
  const edges = placed.map((p) => ({ from: p.parent ? at.get(p.parent)! : { x: 0, y: 0 }, to: at.get(p.node.employee.id)! }));

  const outer = radius[maxDepth] ?? 0;
  const owner = { x: 0, y: -(outer + OWNER_GAP) };
  edges.unshift({ from: owner, to: { x: 0, y: 0 } });

  const xs = [owner.x, ...nodes.map((n) => n.x)];
  const ys = [owner.y, ...nodes.map((n) => n.y)];
  const minX = Math.min(...xs) - LABEL_HALF_W;
  const maxX = Math.max(...xs) + LABEL_HALF_W;
  const minY = Math.min(...ys) - MAP_NODE_R - 16;
  const maxY = Math.max(...ys) + LABEL_BELOW;
  return { centre, owner, nodes, edges, bounds: { x: minX, y: minY, width: maxX - minX, height: maxY - minY } };
}

/** Keep a zoom factor within what stays legible and useful. */
export function clampZoom(scale: number): number {
  return Math.min(3, Math.max(0.25, scale));
}
