/**
 * The navigation registry: all 22 product areas, in one place.
 *
 * Adding a screen for a planned area means: build the page under
 * `src/features/<id>/`, register its route in `routes.tsx`, and flip the area's
 * `status` to "live" here. The rail, context list, command palette, pinning and the
 * planned-state page all read from this list.
 */
import type { LucideIcon } from "lucide-react";
import {
  Activity,
  BarChart3,
  BookOpen,
  Bot,
  Building2,
  Code2,
  Cpu,
  FlaskConical,
  FolderKanban,
  GitBranch,
  HardDrive,
  Home,
  KeyRound,
  ListChecks,
  MessagesSquare,
  Network,
  Settings,
  Sparkles,
  Store,
  Users,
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
 * Delivery phases. Phase 1 is what this build contains. The later phases follow
 * the backend crates in `crates/` (aai-org, aai-tasks, aai-router are in
 * development); keep this table in step with the product roadmap.
 */
export const ROADMAP: Record<number, RoadmapPhase> = {
  1: { number: 1, name: "Foundation", summary: "Model gateway, accounts, live model registry, chat workspace, usage and activity." },
  2: { number: 2, name: "Organisation", summary: "Companies, departments and persistent AI employees." },
  3: { number: 3, name: "Work", summary: "Projects, tasks, workflows, model routing and internal communication." },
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
}

export type HubId = "home" | "company" | "work" | "chat" | "resources" | "build" | "knowledge" | "insight" | "system";

export interface Hub {
  id: HubId;
  label: string;
  icon: LucideIcon;
}

/** The rail, top to bottom. "system" sits apart at the foot of the rail. */
export const HUBS: readonly Hub[] = [
  { id: "home", label: "Home", icon: Home },
  { id: "company", label: "Company", icon: Building2 },
  { id: "work", label: "Work", icon: ListChecks },
  { id: "chat", label: "Chat", icon: MessagesSquare },
  { id: "resources", label: "AI Resources", icon: Cpu },
  { id: "build", label: "Build", icon: Code2 },
  { id: "knowledge", label: "Knowledge", icon: BookOpen },
  { id: "insight", label: "Insight", icon: BarChart3 },
  { id: "system", label: "Settings", icon: Settings },
];

export const NAV_AREAS: readonly NavArea[] = [
  { id: "home", path: "/", label: "Home", icon: Home, hub: "home", status: "live", phase: 1,
    description: "Live overview of connected accounts, available models, today's usage and recent activity.", keywords: "dashboard overview" },
  { id: "workspace", path: "/workspace", label: "AI Workspace", icon: Sparkles, hub: "chat", status: "live", phase: 1,
    description: "Chat with any connected model and switch model or account in the middle of a conversation.", keywords: "chat conversation prompt" },

  { id: "companies", path: "/companies", label: "Companies", icon: Building2, hub: "company", status: "planned", phase: 2,
    description: "Create and run the companies you own: mission, budget and approval policy for each. Every other organisational area hangs off a company." },
  { id: "departments", path: "/departments", label: "Departments", icon: Network, hub: "company", status: "planned", phase: 2,
    description: "Structure each company into departments with a head and a reporting line, so work can be delegated down an organisation chart." },
  { id: "employees", path: "/employees", label: "Employees", icon: Users, hub: "company", status: "planned", phase: 2,
    description: "Hire persistent AI employees with a role, skills, a manager and a model policy, and see what each one is doing.", keywords: "agents staff hire" },

  { id: "projects", path: "/projects", label: "Projects", icon: FolderKanban, hub: "work", status: "planned", phase: 3,
    description: "Group work into projects with objectives and a status, owned by a company." },
  { id: "tasks", path: "/tasks", label: "Tasks", icon: ListChecks, hub: "work", status: "planned", phase: 3,
    description: "Assign tasks with acceptance criteria, dependencies and deadlines to employees, and review the evidence they return." },
  { id: "workflows", path: "/workflows", label: "Workflows", icon: Workflow, hub: "work", status: "planned", phase: 3,
    description: "Define repeatable multi-step processes that hand work between employees, with approval gates for risky steps.", keywords: "automation" },
  { id: "communication", path: "/communication", label: "Communication", icon: MessagesSquare, hub: "chat", status: "planned", phase: 3,
    description: "Channels and direct messages between you and your employees, and between employees, with a durable record.", keywords: "messages channels" },

  { id: "models", path: "/models", label: "AI Models", icon: Bot, hub: "resources", status: "live", phase: 1,
    description: "The live model registry across every account: capabilities, context, pricing and your overrides.", keywords: "registry pricing capabilities" },
  { id: "accounts", path: "/accounts", label: "AI Accounts", icon: KeyRound, hub: "resources", status: "live", phase: 1,
    description: "Provider accounts and API keys, their health, priority and limits.", keywords: "providers api keys anthropic openai" },
  { id: "local", path: "/local", label: "Local AI", icon: Cpu, hub: "resources", status: "live", phase: 1,
    description: "Model servers on this machine: Ollama, LM Studio, llama.cpp, LocalAI and vLLM.", keywords: "ollama lm studio llama.cpp offline" },
  { id: "bridge", path: "/bridge", label: "Bridge Network", icon: Waypoints, hub: "resources", status: "planned", phase: 6,
    description: "Link your own devices so a company can use models and tools running on another machine you control.", keywords: "devices remote" },

  { id: "repositories", path: "/repositories", label: "Repositories", icon: GitBranch, hub: "build", status: "planned", phase: 4,
    description: "Connect source repositories so employees can read code, work on branches and propose changes for review.", keywords: "git source code" },
  { id: "development", path: "/development", label: "Development", icon: Code2, hub: "build", status: "planned", phase: 4,
    description: "Sandboxed development workspaces where employees edit, build and run code under your approval policy." },
  { id: "testing", path: "/testing", label: "Testing", icon: FlaskConical, hub: "build", status: "planned", phase: 4,
    description: "Test runs started by employees, with results attached to the task as completion evidence.", keywords: "qa" },

  { id: "knowledge", path: "/knowledge", label: "Knowledge Base", icon: BookOpen, hub: "knowledge", status: "planned", phase: 5,
    description: "Documents and notes a company's employees can search and cite, with control over who can read what.", keywords: "documents memory" },
  { id: "skills", path: "/skills", label: "Skills", icon: HardDrive, hub: "knowledge", status: "planned", phase: 5,
    description: "Reusable, versioned instructions and tools that can be granted to employees." },
  { id: "marketplace", path: "/marketplace", label: "Marketplace", icon: Store, hub: "knowledge", status: "planned", phase: 6,
    description: "Install skills, employee templates and workflows published by others." },

  { id: "analytics", path: "/analytics", label: "Analytics", icon: BarChart3, hub: "insight", status: "live", phase: 1,
    description: "Usage and cost by account and by model over time, from recorded requests.", keywords: "usage cost tokens spend" },
  { id: "activity", path: "/activity", label: "Activity", icon: Activity, hub: "insight", status: "live", phase: 1,
    description: "The durable event log: everything the system did, newest first.", keywords: "audit log events history" },

  { id: "settings", path: "/settings", label: "Settings", icon: Settings, hub: "system", status: "live", phase: 1,
    description: "Appearance, data location and information about this installation.", keywords: "theme accent preferences about" },
];

const BY_ID = new Map(NAV_AREAS.map((a) => [a.id, a]));

export function areaById(id: string): NavArea | undefined {
  return BY_ID.get(id);
}

/** The area a location belongs to: longest matching path prefix wins, "/" only matches exactly. */
export function areaForPath(pathname: string): NavArea | undefined {
  let best: NavArea | undefined;
  for (const area of NAV_AREAS) {
    const matches = area.path === "/" ? pathname === "/" : pathname === area.path || pathname.startsWith(`${area.path}/`);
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
