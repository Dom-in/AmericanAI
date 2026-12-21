/**
 * The navigation registry: every product area, in one place.
 *
 * Adding a screen for a planned area means: build the page under
 * `src/features/<id>/`, register its route in `routes.tsx`, and flip the area's
 * `status` to "live" here. The rail, the More panel, the list beside the rail, the command
 * palette, pinning and the planned-state page all read from this list.
 */
import type { LucideIcon } from "lucide-react";
import type { WorkCounts } from "@/lib/api";
import { localizeFields } from "@/lib/i18n";
import {
  Activity,
  Archive,
  BarChart3,
  BookOpen,
  Bot,
  BotMessageSquare,
  Building2,
  Code2,
  Compass,
  Cpu,
  Gauge,
  GraduationCap,
  FileBarChart,
  Files,
  FlaskConical,
  FolderKanban,
  GitBranch,
  History,
  HardDrive,
  Hash,
  Home,
  Hourglass,
  KeyRound,
  ListChecks,
  MessagesSquare,
  Network,
  Plug,
  ScrollText,
  Settings,
  ShieldCheck,
  ShieldHalf,
  Sparkles,
  SquareKanban,
  Stethoscope,
  Store,
  Target,
  TerminalSquare,
  UserCog,
  Users,
  Wallet,
  Waypoints,
  Workflow,
} from "lucide-react";

export type AreaStatus = "live" | "planned";

export interface RoadmapPhase {
  number: number;
  name: string;
  summary: string;
}

/**
 * Delivery phases. Which areas this build contains is recorded per area by its
 * `status` in the registry above, not here. Areas still marked "planned" have no
 * screen yet; keep this table in step with the product roadmap.
 */
export const ROADMAP: Record<number, RoadmapPhase> = {
  1: { number: 1, name: "Foundation", summary: "AI accounts, the live list of models, chat, usage and activity." },
  2: { number: 2, name: "Organisation", summary: "Companies, departments and AI employees who stay with them." },
  3: { number: 3, name: "Work", summary: "Projects, tasks, ways of working, choosing the right model and messages between employees." },
  4: { number: 4, name: "Engineering", summary: "Repositories, development workspaces and test runs carried out by employees." },
  5: { number: 5, name: "Knowledge", summary: "Shared knowledge bases and reusable skills." },
  6: { number: 6, name: "Network", summary: "Bridge Network between devices and the marketplace." },
};

export interface NavArea {
  id: string;
  path: string;
  label: string;
  icon: LucideIcon;
  /** The top-level hub (rail entry) this area belongs to. */
  hub: HubId;
  status: AreaStatus;
  phase: number;
  /** What the area does (live) or will do (planned). Shown on planned pages and in the palette. */
  description: string;
  /** Extra words the command palette should match. */
  keywords?: string;
  /**
   * Listed only once there is a use for it: "code" is a connected git account or a repository
   * (`useNavNeeds`). Links, pins and Quick search always reach the area.
   */
  needs?: NavNeed;
}

export type NavNeed = "code";
/** What a person has, so areas that need it are worth listing. */
export type NavNeeds = ReadonlySet<NavNeed>;

export type HubId = "chat" | "home" | "company" | "work" | "resources" | "marketplace" | "insight" | "later" | "system";

export interface Hub {
  id: HubId;
  label: string;
  icon: LucideIcon;
}

/**
 * Every group, in the order the More panel and the full rail show them. "later" holds
 * areas with no screen yet; "system" sits at the foot of the rail.
 */
export const HUBS: readonly Hub[] = [
  { id: "chat", label: "Chat", icon: MessagesSquare },
  { id: "home", label: "Home", icon: Home },
  { id: "company", label: "Company", icon: Building2 },
  { id: "work", label: "Work", icon: ListChecks },
  { id: "resources", label: "Your AI", icon: Cpu },
  { id: "marketplace", label: "Marketplace", icon: Store },
  { id: "insight", label: "Insight", icon: BarChart3 },
  { id: "later", label: "Coming later", icon: Hourglass },
  { id: "system", label: "Settings", icon: Settings },
];

/** The screen the app opens in, and the first button on the rail. */
export const CHAT_PATH = "/chat";

export const NAV_AREAS: readonly NavArea[] = [
  { id: "home", path: "/home", label: "Home", icon: Home, hub: "home", status: "live", phase: 1,
    description: "Live overview of connected accounts, available models, today's usage and recent activity.", keywords: "dashboard overview" },
  { id: "chat", path: CHAT_PATH, label: "Chat", icon: MessagesSquare, hub: "chat", status: "live", phase: 3,
    description: "Talk to the people who work for you: give them work, answer their questions and see what they are doing.", keywords: "messages messenger employees team conversation" },
  // Pins and links use this id and path, so both stay as they are.
  { id: "workspace", path: "/workspace", label: "Model chat", icon: Sparkles, hub: "chat", status: "live", phase: 1,
    description: "Chat with any connected model and switch model or account in the middle of a conversation.", keywords: "chat conversation prompt ai workspace" },
  { id: "assistant", path: "/assistant", label: "Main assistant", icon: BotMessageSquare, hub: "home", status: "live", phase: 3,
    description: "Ask one assistant for anything: it sends the work to the right company and reports back when it is done or needs you.", keywords: "assistant delegate delegation reports pause automatic" },

  { id: "companies", path: "/companies", label: "Companies", icon: Building2, hub: "company", status: "live", phase: 2,
    description: "The companies you own: create one from a template or blank, and see who is working and what is waiting for you.", keywords: "organisation template" },
  { id: "departments", path: "/departments", label: "Departments", icon: Network, hub: "company", status: "live", phase: 2,
    description: "How each company is divided, who heads each department and how many people work in it." },
  { id: "employees", path: "/employees", label: "Employees", icon: Users, hub: "company", status: "live", phase: 2,
    description: "The org chart and employee list: hire, suspend, retire and move people, and see what each one is doing.", keywords: "staff hire org chart organisation" },
  { id: "knowledge", path: "/knowledge", label: "Knowledge Base", icon: BookOpen, hub: "company", status: "live", phase: 5,
    description: "Documents and notes a company's employees can search and cite, with control over who can read what.", keywords: "documents memory notes wiki rules policy faq source" },
  { id: "learned", path: "/learned", label: "What your team has learned", icon: GraduationCap, hub: "company", status: "live", phase: 5,
    description: "What your employees learned from their work, from which task, and whether it helped. Keep, change or forget each lesson.", keywords: "learning lessons improvement mistakes memory self-learning" },

  { id: "tasks", path: "/tasks", label: "Tasks", icon: ListChecks, hub: "work", status: "live", phase: 3,
    description: "Every task as a sortable list: create, assign, start work and follow what happened.", keywords: "tasklist todo assign" },
  { id: "board", path: "/board", label: "Task Board", icon: SquareKanban, hub: "work", status: "live", phase: 3,
    description: "Tasks as cards in status columns. Drag a card to change its status.", keywords: "kanban columns" },
  { id: "agents", path: "/agents", label: "Who is working", icon: UserCog, hub: "work", status: "live", phase: 3,
    description: "Every run: who is working on which model, and who is held up and why.", keywords: "runs working status model" },
  { id: "reviews", path: "/reviews", label: "Approvals", icon: ShieldCheck, hub: "work", status: "live", phase: 3,
    description: "Approve or deny risky actions, and check finished work against its acceptance criteria.", keywords: "reviews approvals approve deny verify" },
  { id: "projects", path: "/projects", label: "Projects", icon: FolderKanban, hub: "work", status: "live", phase: 3,
    description: "Projects with objectives, milestones and tasks; progress counted from the tasks themselves.", keywords: "milestones roadmap objectives" },
  { id: "planning", path: "/planning", label: "Planning", icon: Compass, hub: "work", status: "live", phase: 3,
    description: "Give the CEO an objective; review, revise and approve its plan before any task is created.", keywords: "plan objective ceo roadmap draft approve" },
  { id: "outcomes", path: "/results", label: "Results", icon: Target, hub: "work", status: "live", phase: 3,
    description: "Give an employee a result to reach, with a deadline, a spending limit and proof of what is done.", keywords: "own this result outcome goal job deadline spending limit check-in" },
  { id: "workflows", path: "/workflows", label: "Automations", icon: Workflow, hub: "work", status: "live", phase: 3,
    description: "Scheduled and event-driven automations from starters: switch on or off, run now, decide on held steps, and see every run.", keywords: "automation workflows schedule triggers runs" },
  { id: "files", path: "/files", label: "Files", icon: Files, hub: "work", status: "live", phase: 3,
    description: "Everything your employees made or changed, newest first.", keywords: "library documents deliverables results output made produced" },
  { id: "undo", path: "/undo", label: "Undo changes", icon: History, hub: "work", status: "live", phase: 3,
    description: "Files each run changed, and putting one file or a whole run back as it was before, with confirmation.", keywords: "undo restore revert snapshot files rollback" },
  { id: "communication", path: "/communication", label: "Communication", icon: Hash, hub: "chat", status: "live", phase: 3,
    description: "Channels, announcements and everything your employees wrote to each other, easy to search.", keywords: "messages channels announcements record history search" },

  // /accounts redirects here. The run pages keep /agents (labelled "Who is working").
  { id: "connections", path: "/connections", label: "AI accounts", icon: KeyRound, hub: "resources", status: "live", phase: 1,
    description: "Your accounts with AI services and their API keys: whether they work, which is tried first and their limits.", keywords: "providers api keys subscription sign in claude gemini antigravity deepseek mistral anthropic openai accounts" },
  { id: "resources", path: "/resources", label: "AI health and limits", icon: Gauge, hub: "resources", status: "live", phase: 3,
    description: "Every account and model on this computer: whether it works, recent errors, recorded use, known limits and who is using it now; also the backup order.", keywords: "limits budget cooldown fallback order routing usage quota health" },
  { id: "budgets", path: "/budgets", label: "Spending limits", icon: Wallet, hub: "resources", status: "live", phase: 3,
    description: "Spending and token caps per company and employee, this period's use against each, and the warnings and stops they raised.", keywords: "budget caps spend cost limit incidents money tokens" },
  { id: "models", path: "/models", label: "AI Models", icon: Bot, hub: "resources", status: "live", phase: 1,
    description: "The live list of models from all your accounts: what each can do, how much it can read, its price and your corrections.", keywords: "registry pricing capabilities" },
  { id: "modelCatalog", path: "/models/catalog", label: "Model catalogue", icon: Bot, hub: "resources", status: "live", phase: 1,
    description: "Every model your AI services offer: search, prices, free or paid with the source, favourites, limits and models you added.", keywords: "catalog catalogue models search filter price free tier favourites limits refresh" },
  { id: "providers", path: "/providers", label: "AI services", icon: KeyRound, hub: "resources", status: "live", phase: 1,
    description: "Every AI service you can connect, with a key, by signing in or on this computer: whether it works, what a test costs, and spending limits.", keywords: "provider dashboard vendors aggregators connections sign in subscription spending cap health" },
  { id: "local", path: "/local", label: "Local AI", icon: Cpu, hub: "resources", status: "live", phase: 1,
    description: "Model servers on this machine: Ollama, LM Studio, llama.cpp, LocalAI and vLLM.", keywords: "ollama lm studio llama.cpp offline" },
  { id: "externalAgents", path: "/external-agents", label: "AI apps on this PC", icon: TerminalSquare, hub: "resources", status: "live", phase: 3,
    description: "Coding apps from other companies (Claude Code, Gemini CLI, Copilot CLI): whether they are installed and signed in, and your approval to start them.", keywords: "claude code gemini cli copilot subscription sign in external agent cli" },
  { id: "mcp", path: "/mcp", label: "Outside tools (MCP)", icon: Plug, hub: "resources", status: "live", phase: 5,
    description: "Third-party tool servers: add, approve each step, and decide whether AI employees may use them.", keywords: "mcp model context protocol tools servers plugins" },
  { id: "bridge", path: "/bridge", label: "Bridge Network", icon: Waypoints, hub: "resources", status: "live", phase: 6,
    description: "Link another PC of yours so your companies can use the AI models running on it or give it tasks.", keywords: "devices remote pair another computer pc share local models lan home network" },

  { id: "repositories", path: "/repositories", label: "Repositories", icon: GitBranch, hub: "work", status: "live", phase: 4, needs: "code",
    description: "Connect source repositories so employees can read code, work on branches and propose changes for review.", keywords: "git source code" },
  { id: "development", path: "/development", label: "Development", icon: Code2, hub: "work", status: "live", phase: 4, needs: "code",
    description: "Every task's own copy of a project: what changed in it, what is running, and the build and run actions you approved.", keywords: "workspaces worktree code changes diff build run branch folder" },
  { id: "testing", path: "/testing", label: "Testing", icon: FlaskConical, hub: "later", status: "planned", phase: 4,
    description: "Test runs started by employees, with results attached to the task as completion evidence.", keywords: "qa" },

  { id: "skills", path: "/skills", label: "Skills", icon: HardDrive, hub: "resources", status: "live", phase: 5,
    description: "Installed skill packages: instructions employees can be given, with their approval, on/off state and assignments.", keywords: "skills packages instructions grants" },

  // The Marketplace: one page with a tab per kind (features/marketplace). Each area flips to
  // "live" when its tab is registered there; until then its path shows the planned page.
  { id: "marketplaceAgents", path: "/marketplace/agents", label: "Agents", icon: Bot, hub: "marketplace", status: "live", phase: 6,
    description: "Ready-made agent profiles to add to a company's hiring options: official ones from AmericanAI and reviewed packages from your sources.", keywords: "marketplace store agents employee templates profiles roles hire hiring" },
  { id: "marketplaceSkills", path: "/marketplace/skills", label: "Skills", icon: Sparkles, hub: "marketplace", status: "live", phase: 6,
    description: "Skills published by others: what each one does, who made it and what it may use, before you install it.", keywords: "marketplace store skills plugins browse install" },
  { id: "marketplaceApps", path: "/marketplace/apps", label: "Apps", icon: Plug, hub: "marketplace", status: "live", phase: 6,
    description: "Connect GitHub, Linear, Notion and other apps: what each can do, what it needs from you, and who may use it.", keywords: "marketplace store apps plugins integrations connect github linear notion trello slack telegram" },

  { id: "analytics", path: "/analytics", label: "Analytics", icon: BarChart3, hub: "insight", status: "live", phase: 1,
    description: "Usage and cost by account and by model over time, from recorded requests.", keywords: "usage cost tokens spend" },
  { id: "reports", path: "/reports", label: "Reports", icon: FileBarChart, hub: "insight", status: "live", phase: 2,
    description: "Cost, performance and workforce reports computed from recorded data, with what is unknown said plainly.", keywords: "report cost spend performance reliability workforce employees" },
  { id: "activity", path: "/activity", label: "Activity", icon: Activity, hub: "insight", status: "live", phase: 1,
    description: "What the workforce and the system did, live: filter by company, employee, task, kind and time; work on one task is grouped.", keywords: "events history timeline log workforce" },
  { id: "audit", path: "/audit", label: "Security log", icon: ScrollText, hub: "insight", status: "live", phase: 2,
    description: "The tamper-evident security trail: who did what, allowed or refused, and whether the trail is intact.", keywords: "audit security trail integrity permissions denied" },

  { id: "settings", path: "/settings", label: "Settings", icon: Settings, hub: "system", status: "live", phase: 1,
    description: "Appearance, data location and information about this installation.", keywords: "theme accent preferences about discord rich presence status activity updates" },
  { id: "backups", path: "/backups", label: "Backups", icon: Archive, hub: "system", status: "live", phase: 1,
    description: "Back up your data now, copy backups elsewhere and restore one, with a safety copy first.", keywords: "backup restore export recovery archive" },
  { id: "permissions", path: "/permissions", label: "What AI may do", icon: ShieldHalf, hub: "system", status: "live", phase: 3,
    description: "What your employees may do without asking you, how to take that back, and what nobody is ever allowed to do.", keywords: "grants permissions revoke standing allow refused security" },
  { id: "checkup", path: "/checkup", label: "Health check", icon: Stethoscope, hub: "system", status: "live", phase: 3,
    description: "Check your setup for risky settings, stale backups, stuck work and other problems, with a fix where one is known.", keywords: "health check checkup diagnose doctor problems setup" },
];

const BY_ID = new Map(NAV_AREAS.map((a) => [a.id, a]));

export function areaById(id: string): NavArea | undefined {
  return BY_ID.get(id);
}

/** The area a location belongs to: the longest matching path prefix wins. */
export function areaForPath(pathname: string): NavArea | undefined {
  let best: NavArea | undefined;
  for (const area of NAV_AREAS) {
    const matches = pathname === area.path || pathname.startsWith(`${area.path}/`);
    if (matches && (!best || area.path.length > best.path.length)) best = area;
  }
  return best;
}

/** Pinned areas in the user's order, ignoring ids that no longer exist. */
export function pinnedAreas(pinned: readonly string[]): NavArea[] {
  return pinned.map((id) => BY_ID.get(id)).filter((a): a is NavArea => a !== undefined);
}

export function togglePinned(pinned: readonly string[], id: string): string[] {
  return pinned.includes(id) ? pinned.filter((p) => p !== id) : [...pinned, id];
}

export function hubById(id: HubId): Hub {
  return HUBS.find((h) => h.id === id) ?? HUBS[0]!;
}

export function areasOfHub(id: HubId): NavArea[] {
  return NAV_AREAS.filter((a) => a.hub === id);
}

/** The areas worth listing: without those whose need is not met, except the open one. */
export function listedAreas(areas: readonly NavArea[], has: NavNeeds, current?: NavArea): NavArea[] {
  return areas.filter((a) => !a.needs || has.has(a.needs) || a.id === current?.id);
}

/** A hub is planned only when nothing in it is built yet. */
export function hubIsPlanned(id: HubId): boolean {
  return areasOfHub(id).every((a) => a.status === "planned");
}

/**
 * Where a hub's rail button leads: the area last visited in it, else its first
 * built area, else its first area (which shows the planned state).
 */
export function hubLanding(id: HubId, lastVisited?: string): NavArea {
  const areas = areasOfHub(id);
  return areas.find((a) => a.id === lastVisited) ?? areas.find((a) => a.status === "live") ?? areas[0]!;
}

/** A live count beside an area, from the work counts the backend reports. */
export interface NavBadge {
  count: number;
  /** "waiting" needs the user; "unread" counts conversations with unread messages; "working" is information only. */
  kind: "waiting" | "unread" | "working";
}

/** Counts by area id. Only a real, non-zero count gets one; nothing shows before they load. */
export function navBadges(counts: Pick<WorkCounts, "working" | "pending_approvals" | "reviewing_tasks"> | undefined, unreadChats = 0): Map<string, NavBadge> {
  const badges = new Map<string, NavBadge>();
  if (unreadChats > 0) badges.set("chat", { count: unreadChats, kind: "unread" });
  if (!counts) return badges;
  const waiting = counts.pending_approvals + counts.reviewing_tasks;
  if (waiting > 0) badges.set("reviews", { count: waiting, kind: "waiting" });
  if (counts.working > 0) badges.set("agents", { count: counts.working, kind: "working" });
  return badges;
}

/** One button on the rail. */
export interface RailItem {
  key: string;
  label: string;
  icon: LucideIcon;
  to: string;
  active: boolean;
  badge?: NavBadge;
}

export interface Rail {
  main: RailItem[];
  /** Pins, what waits for the user, and the open area when nothing else stands for it. */
  extra: RailItem[];
  foot: RailItem[];
}

/** What a new user sees, plus Settings at the foot: five icons in all. */
const SIMPLE_AREAS = ["chat", "tasks", "activity"] as const;

/**
 * The rail for this moment. Simple by default; `showAll` puts every group on it. Approvals
 * appear by themselves while something waits, so safety never depends on finding a menu.
 */
export function railFor(opts: { showAll: boolean; current: NavArea | undefined; pinned: readonly string[]; badges: ReadonlyMap<string, NavBadge>; lastVisited?: ReadonlyMap<HubId, string> }): Rail {
  const { showAll, current, pinned, badges, lastVisited } = opts;
  const ofArea = (a: NavArea): RailItem => ({ key: a.id, label: a.label, icon: a.icon, to: a.path, active: current?.id === a.id, badge: badges.get(a.id) });
  const ofHub = (id: HubId): RailItem => {
    const hub = hubById(id);
    // The chat hub is the chat: its unread count shows on it as on the simple rail.
    return { key: `hub-${id}`, label: hub.label, icon: hub.icon, to: hubLanding(id, lastVisited?.get(id)).path, active: current?.hub === id, badge: id === "chat" ? badges.get("chat") : undefined };
  };
  const [chat, tasks, activity] = SIMPLE_AREAS.map((id) => ofArea(BY_ID.get(id)!)) as [RailItem, RailItem, RailItem];
  const main = showAll ? HUBS.filter((h) => h.id !== "later" && h.id !== "system").map((h) => ofHub(h.id)) : [chat, tasks, ofHub("marketplace"), activity];
  const foot = showAll ? [ofHub("system")] : [ofArea(BY_ID.get("settings")!)];

  const shown = new Set([...main, ...foot].map((i) => i.key));
  const extra: RailItem[] = [];
  const add = (a: NavArea | undefined) => {
    if (!a || shown.has(a.id)) return;
    shown.add(a.id);
    extra.push(ofArea(a));
  };
  if (badges.get("reviews")) add(BY_ID.get("reviews"));
  pinnedAreas(pinned).forEach(add);
  if (![...main, ...foot].some((i) => i.active)) add(current);
  return { main, extra, foot };
}

/** The groups in the More panel: everything that is not already one of the simple rail's buttons. */
export function moreGroups(has: NavNeeds, current?: NavArea): { hub: Hub; areas: NavArea[] }[] {
  const onRail = new Set<string>([...SIMPLE_AREAS, "settings"]);
  // What is not built yet goes last, under everything that works.
  return [...HUBS.filter((h) => h.id !== "marketplace" && h.id !== "later"), hubById("later")]
    .map((hub) => ({ hub, areas: listedAreas(areasOfHub(hub.id), has, current).filter((a) => !onRail.has(a.id)) }))
    .filter((g) => g.areas.length > 0);
}

// Labels and descriptions follow the app language (keys in lib/i18n/locales/<locale>/nav.ts);
// the English above is the fallback for anything not yet translated.
for (const phase of Object.values(ROADMAP)) localizeFields(phase, `nav.phase.${phase.number}`, ["name", "summary"]);
for (const hub of HUBS) localizeFields(hub, `nav.hub.${hub.id}`, ["label"]);
for (const area of NAV_AREAS) localizeFields(area, `nav.area.${area.id}`, ["label", "description"]);
