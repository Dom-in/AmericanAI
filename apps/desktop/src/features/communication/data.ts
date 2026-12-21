/** Server state of the Communication page. */
import { listen } from "@tauri-apps/api/event";
import { keepPreviousData, useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import { failText } from "@/components/LoadProblem";
import { hasBackend } from "@/lib/api";
import { COMMUNICATION_CHANGED, communicationApi, type ChannelDraft, type PageAt, type RecordQuery } from "@/lib/api-communication";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { createInvalidator } from "@/lib/invalidation";
import { toast } from "@/lib/toast";
import { newerPage, olderPage } from "./logic";

/** Keeps the page current while it is open: employees write without any event on the bus. */
export function useCommunicationEvents(): void {
  const client = useQueryClient();
  useEffect(() => {
    if (!hasBackend()) return;
    let disposed = false;
    let off: (() => void) | undefined;
    const stale = createInvalidator(client);
    listen(COMMUNICATION_CHANGED, () => stale.add([queryKeys.communication]))
      .then((unlisten) => (disposed ? unlisten() : (off = unlisten)))
      .catch((e: unknown) => toast("error", t("lib.liveUpdatesUnavailable"), String(e)));
    return () => {
      disposed = true;
      stale.dispose();
      off?.();
    };
  }, [client]);
}

export const useRecord = (query: RecordQuery) =>
  useQuery({ queryKey: queryKeys.communicationList(query), queryFn: () => communicationApi.list(query), enabled: hasBackend(), placeholderData: keepPreviousData });

/** One conversation, newest page first. With `at` it opens at that message and both directions load on request. */
export const useThread = (channelId: string, at: string | null) =>
  useInfiniteQuery({
    queryKey: queryKeys.communicationThread(channelId, at),
    queryFn: ({ pageParam }) => communicationApi.page(channelId, pageParam),
    initialPageParam: (at ? { at: "up_to", message_id: at } : null) as PageAt | null,
    getNextPageParam: (last, _all, from) => olderPage(last, from),
    getPreviousPageParam: (first, _all, from) => newerPage(first, from),
    enabled: hasBackend(),
  });

export const useRecordSearch = (text: string, query: RecordQuery) =>
  useInfiniteQuery({
    queryKey: queryKeys.communicationSearch(text, query),
    queryFn: ({ pageParam }) => communicationApi.search(text, query, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => (last.has_more ? (last.messages[last.messages.length - 1]?.id ?? null) : null),
    enabled: hasBackend() && text !== "",
  });

function useRefresh() {
  const client = useQueryClient();
  return () => client.invalidateQueries({ queryKey: queryKeys.communication });
}

export function useSaveChannel() {
  const refresh = useRefresh();
  return useMutation({
    mutationFn: ({ channelId, companyId, draft }: { channelId: string | null; companyId: string; draft: ChannelDraft }) => (channelId ? communicationApi.update(channelId, draft) : communicationApi.create(companyId, draft)),
    onSuccess: refresh,
  });
}

export function useAnnouncing() {
  const refresh = useRefresh();
  return useMutation({ mutationFn: ({ companyId, body }: { companyId: string; body: string }) => communicationApi.announce(companyId, body), onSuccess: refresh });
}

export function useArchiveChannel(channelId: string) {
  const refresh = useRefresh();
  return useMutation({
    mutationFn: (archived: boolean) => communicationApi.setArchived(channelId, archived),
    onSuccess: (_, archived) => {
      toast("success", t(archived ? "communication.archivedNow" : "communication.openAgain"));
      return refresh();
    },
    onError: (e) => toast("error", t("communication.archiveFailed"), failText(e)),
  });
}

export function usePost(channelId: string) {
  const refresh = useRefresh();
  return useMutation({ mutationFn: (body: string) => communicationApi.post(channelId, body), onSuccess: refresh });
}

export function useMarkRead(channelId: string) {
  const refresh = useRefresh();
  return useMutation({ mutationFn: (upto: string) => communicationApi.markRead(channelId, upto), onSuccess: refresh });
}
