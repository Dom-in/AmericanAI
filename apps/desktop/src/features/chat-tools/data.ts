/** Server state of the chat tools. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useSyncExternalStore } from "react";
import { failText } from "@/components/LoadProblem";
import { hasBackend } from "@/lib/api";
import type { MessageId } from "@/lib/api-chat";
import { chatToolsApi, type ChatQuote } from "@/lib/api-chat-tools";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { heldUnread, quotes } from "./keyed";

const PINS = [...queryKeys.teamChat, "pins"] as const;

/** Employee ids, first pinned first. */
export const useChatPins = () => useQuery({ queryKey: PINS, queryFn: chatToolsApi.pins, enabled: hasBackend() });

export function useSetPinned(employeeId: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (pinned: boolean) => chatToolsApi.setPinned(employeeId, pinned),
    onSuccess: (pins) => client.setQueryData(PINS, pins),
    onError: (e) => toast("error", t("chatTools.pinFailed"), failText(e)),
  });
}

/** Archive or bring back a conversation. The list and the pins both change. */
export function useSetArchived(employeeId: string, name: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (archived: boolean) => chatToolsApi.setArchived(employeeId, archived),
    onSuccess: (_, archived) => {
      void client.invalidateQueries({ queryKey: queryKeys.teamChat });
      if (archived) toast("info", t("chatTools.archivedDone", { name }));
    },
    onError: (e) => toast("error", t("chatTools.archiveFailed"), failText(e)),
  });
}

/** Mark unread from a message on (`null`: their newest message) and keep it unread while it is open. */
export function useMarkUnread(employeeId: string, onMarked?: () => void) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (from: MessageId | null) => {
      // Held before the answer: the refreshed unread count must not trigger "seen" in between.
      heldUnread.set(employeeId, true);
      return chatToolsApi.markUnread(employeeId, from);
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: queryKeys.teamChat });
      toast("info", t("chatTools.markedUnread"));
      onMarked?.();
    },
    onError: (e) => {
      heldUnread.set(employeeId, null);
      toast("error", t("chatTools.markUnreadFailed"), failText(e));
    },
  });
}

/** The passage this conversation's message box is answering. */
export function useQuote(employeeId: string): [ChatQuote | null, (quote: ChatQuote | null) => void] {
  const quote = useSyncExternalStore(quotes.subscribe, () => quotes.get(employeeId));
  return [quote, useCallback((q: ChatQuote | null) => quotes.set(employeeId, q), [employeeId])];
}
