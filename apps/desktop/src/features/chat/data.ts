/** Server state of the chat screen. Kept fresh by the message and run events (lib/events.ts). */
import { listen } from "@tauri-apps/api/event";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";
import { hasBackend } from "@/lib/api";
import { CHAT_DELTA_EVENT, chatApi, type ChatDelta, type ChatPage, type ChatReply } from "@/lib/api-chat";
import { chatToolsApi, type ChatQuote } from "@/lib/api-chat-tools";
import { quotes } from "@/features/chat-tools";
import { keepRecording, recordings } from "@/features/voice/recordings";
import type { Attachment } from "@/lib/api-attachments";
import { appName } from "@/features/external-agents/logic";
import { extAgentsApi } from "@/lib/api-ext-agents";
import { fallbackChainApi } from "@/lib/api-staffing";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { modelName } from "@/lib/modelName";
import { useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { joinDraft } from "./replies";
import { drafts, withDraft } from "./stored";

const PAGE = 50;

export const useChatList = () => useQuery({ queryKey: queryKeys.teamChatList, queryFn: chatApi.list, enabled: hasBackend() });

/** The conversation, newest page first; older pages load on request. */
export const useChatPages = (employeeId: string) =>
  useInfiniteQuery({
    queryKey: queryKeys.teamChatPage(employeeId),
    queryFn: ({ pageParam }) => chatApi.page(employeeId, { before: pageParam ?? undefined, limit: PAGE }),
    initialPageParam: null as string | null,
    getNextPageParam: (last: ChatPage) => (last.has_more ? (last.messages[0]?.id ?? null) : null),
    enabled: hasBackend(),
  });

/**
 * The text of an answer while it is written. `fresh`: the page was read after this screen
 * opened. Before that its text may be old and have a gap, so nothing is shown yet.
 */
export function useLiveText(employeeId: string, reply: ChatReply, fresh: boolean): string {
  const [heard, setHeard] = useState({ id: reply.id, text: "" });
  useEffect(() => {
    if (!hasBackend()) return;
    let gone = false;
    let off: (() => void) | undefined;
    listen<ChatDelta>(CHAT_DELTA_EVENT, ({ payload: d }) => {
      if (d.employee_id === employeeId && d.reply_id === reply.id) setHeard((h) => ({ id: d.reply_id, text: (h.id === d.reply_id ? h.text : "") + d.text }));
    })
      .then((stop) => (gone ? stop() : (off = stop)))
      .catch((e: unknown) => toast("error", t("lib.liveUpdatesUnavailable"), String(e)));
    return () => {
      gone = true;
      off?.();
    };
  }, [employeeId, reply.id]);
  return fresh ? joinDraft(reply.draft ?? "", heard.id === reply.id ? heard.text : "") : "";
}

export interface Outgoing {
  key: number;
  text: string;
  /** The passage it answers. */
  quote: ChatQuote | null;
  /** Its voice recording. */
  recording: Attachment | null;
  error: Error | null;
}

/** Posts a message, with the passage it answers if there is one. */
export const postMessage = (employeeId: string, text: string, quote: ChatQuote | null) => (quote ? chatToolsApi.reply(employeeId, text, quote) : chatApi.post(employeeId, text));

let outgoingKey = 0;
/** Messages on their way, shown at once. A failed one stays until it is sent again or put back. */
export function useSendMessage(employeeId: string) {
  const client = useQueryClient();
  const [outgoing, setOutgoing] = useState<Outgoing[]>([]);
  const post = useMutation({ mutationFn: (m: { text: string; quote: ChatQuote | null }) => postMessage(employeeId, m.text, m.quote) });
  const { mutateAsync } = post;
  const open = useRef(true);
  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);
  const drop = useCallback((key: number) => setOutgoing((all) => all.filter((o) => o.key !== key)), []);
  const send = useCallback(
    async (text: string, quote: ChatQuote | null = null, recording: Attachment | null = null) => {
      const key = ++outgoingKey;
      setOutgoing((all) => [...all, { key, text, quote, recording, error: null }]);
      try {
        const sent = await mutateAsync({ text, quote });
        if (recording) await keepRecording(client, employeeId, sent.id, recording);
        // The sent bubble is replaced by the stored message, not shown twice or missing in between.
        await client.invalidateQueries({ queryKey: queryKeys.teamChat });
        drop(key);
      } catch (e) {
        const error = e instanceof Error ? e : new Error(String(e));
        if (open.current) setOutgoing((all) => all.map((o) => (o.key === key ? { ...o, error } : o)));
        else {
          // The owner has moved to another conversation: the text goes back to this one's message box.
          drafts.set((d) => withDraft(d, employeeId, [text, d[employeeId]].filter(Boolean).join("\n\n")));
          if (recording) recordings.set(employeeId, recording);
          if (quote && !quotes.get(employeeId)) quotes.set(employeeId, quote);
          toast("error", t("chat.notSentDraftKept"), error);
        }
      }
    },
    [client, drop, employeeId, mutateAsync],
  );
  return { outgoing, send, drop };
}

/**
 * The model this employee tries first, from their saved fallback chain. `null` while it is not
 * known; "automatic" when no chain is saved and the app picks a model for each request.
 * `practice`: it is the built-in practice mode, which answers nothing real.
 */
export function useFirstModel(employeeId: string): { name: string; practice: boolean } | "automatic" | null {
  const chain = useQuery({ queryKey: [...queryKeys.staffing, "chain", employeeId], queryFn: () => fallbackChainApi.getChain(employeeId), enabled: hasBackend() });
  const models = useModels();
  if (!chain.data) return null;
  const first = chain.data.chain?.steps.find((s) => s.type === "try");
  if (!first) return "automatic";
  const t = first.target;
  const provider = t.kind === "provider" ? t.provider : models.data?.find((m) => m.account_id === t.account_id)?.provider;
  return { name: modelName(models.data, t.model_id, t.kind === "provider" ? null : t.account_id, t.kind === "provider" ? t.provider : null), practice: provider === "mock" };
}

export { modelName } from "@/lib/modelName";

/**
 * The agent app this employee answers through ("Claude Code"), as chosen under AI apps on this PC.
 * `null`: none, they answer with a model. `undefined` while it is not known.
 */
export function useAnswersThrough(employeeId: string): string | null | undefined {
  const staffing = useQuery({ queryKey: [...queryKeys.extAgents, "staffing", employeeId], queryFn: () => extAgentsApi.staffing(employeeId), enabled: hasBackend() });
  const id = staffing.data ?? null;
  // Looks for the app on this computer, so it is asked once, only for its name.
  const app = useQuery({
    queryKey: [...queryKeys.extAgents, "name", id],
    queryFn: async () => {
      const v = await extAgentsApi.status(id as string);
      return { name: v.spec.display_name, preset: v.preset ?? null };
    },
    enabled: id !== null,
    staleTime: Infinity,
  });
  if (staffing.isError) return null;
  if (staffing.data === undefined) return undefined;
  return id === null ? null : ((app.data && appName(app.data.name, app.data.preset)) ?? (app.isError ? id : undefined));
}
