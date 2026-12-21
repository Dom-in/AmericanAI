/**
 * The chats, apps and skills quick search finds, as palette rows. Employees, tasks and
 * conversations come from the backend search (features/search); this adds what the app
 * already lists elsewhere. Every list is read through a command that asks who is signed in,
 * and chats only cover the companies that person may see (see logic.ts).
 */
import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { useNavigate } from "react-router";
import { hasBackend } from "@/lib/api";
import { APPS_QUERY_KEY, appsApi } from "@/lib/api-apps";
import { chatApi } from "@/lib/api-chat";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import type { PaletteCommand } from "@/lib/palette";
import { marketKeys, skillMarketApi } from "@/features/marketplace/skills/api";
import { appHits, chatHits, rankHits, skillHits, type QuickHit, type QuickKind } from "./logic";

const SECTION: Record<QuickKind, () => string> = {
  chat: () => t("quickSearch.section.chats"),
  app: () => t("quickSearch.section.apps"),
  skill: () => t("quickSearch.section.skills"),
};

/** Hits as palette rows that open their screen. */
export function hitCommands(hits: readonly QuickHit[], go: (href: string) => void): PaletteCommand[] {
  return hits.map((hit) => ({ id: `quick-${hit.id}`, section: SECTION[hit.kind](), title: hit.title, hint: hit.hint, run: () => go(hit.href) }));
}

/** Matching chats, and matching Marketplace apps and skills, each best first. Empty while the query is. */
export function useQuickSearch(query: string, open: boolean): { chats: PaletteCommand[]; market: PaletteCommand[] } {
  const navigate = useNavigate();
  const searching = open && query.trim() !== "" && hasBackend();
  // The same queries (and cache) as the chat screen and the Marketplace.
  const chats = useQuery({ queryKey: queryKeys.teamChatList, queryFn: chatApi.list, enabled: searching });
  const apps = useQuery({ queryKey: APPS_QUERY_KEY, queryFn: appsApi.list, enabled: searching });
  const skills = useQuery({ queryKey: marketKeys.marketplace, queryFn: skillMarketApi.marketplace, enabled: searching });

  const all = useMemo(() => [...chatHits(chats.data), ...appHits(apps.data?.apps), ...skillHits(skills.data?.items)], [chats.data, apps.data, skills.data]);
  return useMemo(() => {
    const hits = searching ? rankHits(all, query) : [];
    const go = (href: string) => void navigate(href);
    return { chats: hitCommands(hits.filter((h) => h.kind === "chat"), go), market: hitCommands(hits.filter((h) => h.kind !== "chat"), go) };
  }, [searching, all, query, navigate]);
}
