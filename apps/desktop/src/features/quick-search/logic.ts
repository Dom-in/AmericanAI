/**
 * Quick search (Ctrl+K): the records it finds besides the backend search, from lists the app
 * already loads. Pure, so the tests can check what is found and in which order.
 *
 * - Chats come from `team_chat_list`, which the backend fills only with the companies the
 *   signed-in person may see (aai-app team_chat.rs). Nothing here widens that list.
 * - Apps and skills come from the Marketplace catalogue (`apps_list`, `skill_marketplace`).
 *   They are what the app offers, not company records.
 */
import type { AppCard } from "@/lib/api-apps";
import type { ChatList } from "@/lib/api-chat";
import { matchScore } from "@/lib/palette";
import type { MarketItem } from "@/features/marketplace/skills/api";

export type QuickKind = "chat" | "app" | "skill";

export interface QuickHit {
  kind: QuickKind;
  /** Unique across all hits. */
  id: string;
  title: string;
  /** Secondary text: the role and company of a chat, the publisher of an app or skill. */
  hint?: string;
  /** The screen it opens. */
  href: string;
}

/** Results shown per kind, so one long list cannot push the others out of view. */
export const PER_KIND = 5;

/** Every person the signed-in person can chat with, as the backend listed them. */
export function chatHits(list: ChatList | undefined): QuickHit[] {
  if (!list) return [];
  const showCompany = list.companies.length > 1;
  return list.companies.flatMap((company) =>
    company.employees.map((row) => ({
      kind: "chat" as const,
      id: `chat-${row.employee_id}`,
      title: row.name,
      hint: [row.title, showCompany ? company.name : null].filter((p): p is string => !!p).join(" · ") || undefined,
      href: `/chat/${encodeURIComponent(row.employee_id)}`,
    })),
  );
}

export function appHits(cards: readonly AppCard[] | undefined): QuickHit[] {
  return (cards ?? []).map((card) => ({
    kind: "app" as const,
    id: `app-${card.app.id}`,
    title: card.app.name,
    hint: card.app.publisher || undefined,
    href: `/marketplace/apps/${encodeURIComponent(card.app.id)}`,
  }));
}

/** Skill packages; packages that hold only agent profiles belong to the Agents tab and are left out. */
export function skillHits(items: readonly MarketItem[] | undefined): QuickHit[] {
  return (items ?? [])
    .filter((item) => item.skills.length > 0 || (item.agents ?? []).length === 0)
    .map((item) => ({
      kind: "skill" as const,
      id: `skill-${item.key}`,
      title: item.name,
      hint: item.publisher || undefined,
      href: `/marketplace/skills/${encodeURIComponent(item.key)}`,
    }));
}

/**
 * Hits whose name matches `query`, best first within each kind, at most `perKind` of each.
 * Kinds keep the order they come in. Scattered letters count only from three typed characters,
 * so two letters do not match half the catalogue. An empty query finds nothing.
 */
export function rankHits(hits: readonly QuickHit[], query: string, perKind = PER_KIND): QuickHit[] {
  const q = query.trim();
  if (q === "") return [];
  // matchScore: contiguous matches score 600 and up, scattered letters at most 500.
  const floor = q.length < 3 ? 501 : 1;
  const scored = hits
    .map((hit, index) => ({ hit, index, score: matchScore(q, hit.title) }))
    .filter((s): s is { hit: QuickHit; index: number; score: number } => s.score !== null && s.score >= floor);
  const kinds = [...new Set(hits.map((h) => h.kind))];
  return kinds.flatMap((kind) =>
    scored
      .filter((s) => s.hit.kind === kind)
      .sort((a, b) => b.score - a.score || a.index - b.index)
      .slice(0, perKind)
      .map((s) => s.hit),
  );
}
