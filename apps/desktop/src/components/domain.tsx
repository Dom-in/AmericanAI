/** Presentation of backend concepts shared by several screens. */
import { Activity, Bot, Building2, Check, CircleHelp, KeyRound, ListChecks, Minus, OctagonX, Settings, Users, Zap, type LucideIcon } from "lucide-react";
import type { AccountHealth, AppEvent, Capabilities, ProviderAccount, ProviderDescriptor, Support } from "@/lib/api";
import { failureCopy } from "@/lib/failures";
import { formatClock, formatRelative, formatUntil, humanize } from "@/lib/format";
import { CAPABILITIES, SUPPORT_LABEL } from "@/lib/models";
import { Badge, Status, cx, type Tone } from "./ui";

// ---- account health ---------------------------------------------------------

export function healthTone(account: Pick<ProviderAccount, "enabled" | "health">): { tone: Tone; label: string } {
  if (!account.enabled) return { tone: "neutral", label: "Disabled" };
  switch (account.health.status) {
    case "healthy":
      return { tone: "ok", label: "Healthy" };
    case "degraded":
      return { tone: "warn", label: "Degraded" };
    case "unavailable":
      return { tone: "danger", label: "Unavailable" };
    case "unknown":
      return { tone: "neutral", label: "Not tested" };
  }
}

export function HealthStatusMark({ account }: { account: Pick<ProviderAccount, "enabled" | "health"> }) {
  const { tone, label } = healthTone(account);
  return <Status tone={tone}>{label}</Status>;
}

/** Whether the account is in a cooldown that has not lapsed yet. */
export function cooldownActive(health: AccountHealth, now: Date = new Date()): boolean {
  return health.unavailable_until != null && new Date(health.unavailable_until).getTime() > now.getTime();
}

/** One line explaining the account's last failure and cooldown, or its last success. */
export function HealthDetail({ health }: { health: AccountHealth }) {
  if (health.status === "healthy" || (health.status === "unknown" && !health.last_error)) {
    return <span className="muted">{health.last_success_at ? `Last successful contact ${formatRelative(health.last_success_at)}` : "No request has been made yet"}</span>;
  }
  const copy = failureCopy(health.last_error_kind);
  return (
    <span className="health-detail">
      <strong>{copy.title}</strong>
      {health.last_error_at && <span className="muted"> · {formatRelative(health.last_error_at)}</span>}
      {cooldownActive(health) && health.unavailable_until && <span className="muted"> · cooling down, usable {formatUntil(health.unavailable_until)}</span>}
      {health.consecutive_failures > 1 && <span className="muted"> · {health.consecutive_failures} failures in a row</span>}
    </span>
  );
}

export function ProviderMark({ descriptor }: { descriptor: Pick<ProviderDescriptor, "kind" | "local"> }) {
  if (descriptor.kind === "mock") return <Badge tone="warn">Mock</Badge>;
  return descriptor.local ? <Badge tone="accent">Local</Badge> : <Badge>Cloud API</Badge>;
}

// ---- capabilities -----------------------------------------------------------

const SUPPORT_ICON: Record<Support, LucideIcon> = { yes: Check, no: Minus, unknown: CircleHelp };

/** One capability with its three-valued state. Yes, No and Unknown differ in shape, icon and text, not only colour. */
export function CapabilityMark({ label, support, long }: { label: string; support: Support; long?: string }) {
  const Icon = SUPPORT_ICON[support];
  return (
    <span className={cx("cap", `cap-${support}`)} title={`${long ?? label}: ${SUPPORT_LABEL[support]}`}>
      <Icon size={11} aria-hidden />
      {label}
      <span className="sr-only">: {SUPPORT_LABEL[support]}</span>
    </span>
  );
}

export function CapabilityRow({ capabilities, only }: { capabilities: Capabilities; only?: readonly string[] }) {
  return (
    <span className="cap-row">
      {CAPABILITIES.filter((c) => !only || only.includes(c.key)).map((c) => (
        <CapabilityMark key={c.key} label={c.short} long={c.label} support={capabilities[c.key]} />
      ))}
    </span>
  );
}

export function CapabilityLegend() {
  return (
    <span className="cap-legend" aria-label="Capability legend">
      <CapabilityMark label="Yes" support="yes" long="Supported" />
      <CapabilityMark label="No" support="no" long="Not supported" />
      <CapabilityMark label="Unknown" support="unknown" long="Not reported by the provider" />
    </span>
  );
}

// ---- events -----------------------------------------------------------------

export interface EventGroup {
  id: string;
  label: string;
  icon: LucideIcon;
  prefixes: readonly string[];
}

/** Event kinds grouped for filtering. A kind belongs to the first group whose prefix it starts with. */
export const EVENT_GROUPS: readonly EventGroup[] = [
  { id: "requests", label: "Model requests", icon: Zap, prefixes: ["model_request", "model_fallback"] },
  { id: "accounts", label: "Accounts", icon: KeyRound, prefixes: ["account_"] },
  { id: "models", label: "Models", icon: Bot, prefixes: ["models_"] },
  { id: "emergency", label: "Emergency stop", icon: OctagonX, prefixes: ["emergency_"] },
  { id: "settings", label: "Settings", icon: Settings, prefixes: ["settings_"] },
  { id: "organisation", label: "Organisation", icon: Building2, prefixes: ["company_", "department_", "employee_", "manager_"] },
  { id: "work", label: "Work", icon: ListChecks, prefixes: ["project_", "task_"] },
  { id: "agents", label: "Agents", icon: Users, prefixes: ["agent_"] },
];

export function eventGroupOf(kind: string): EventGroup | undefined {
  return EVENT_GROUPS.find((g) => g.prefixes.some((p) => kind.startsWith(p)));
}

function payloadField(payload: unknown, key: string): unknown {
  return typeof payload === "object" && payload !== null ? (payload as Record<string, unknown>)[key] : undefined;
}

export function eventTone(event: AppEvent): Tone {
  if (event.kind === "emergency_stop") return "danger";
  if (event.kind === "model_request_completed" && payloadField(event.payload, "success") === false) return "danger";
  if (event.kind === "agent_failed") return "danger";
  if (event.kind === "account_health_changed") {
    const status = payloadField(event.payload, "status");
    return status === "healthy" ? "ok" : status === "unknown" ? "neutral" : status === "degraded" ? "warn" : "danger";
  }
  return "neutral";
}

/** A compact activity line: time, kind, summary. Used on Home; the Activity screen has a fuller row. */
export function ActivityLine({ event }: { event: AppEvent }) {
  const Icon = eventGroupOf(event.kind)?.icon ?? Activity;
  const tone = eventTone(event);
  return (
    <li className="activity-line">
      <Icon size={14} aria-hidden className={cx("activity-icon", tone !== "neutral" && `tone-${tone}`)} />
      <span className="activity-summary selectable" title={humanize(event.kind)}>
        {event.summary}
      </span>
      <time className="activity-time num" dateTime={event.at} title={formatRelative(event.at)}>
        {formatClock(event.at)}
      </time>
    </li>
  );
}
