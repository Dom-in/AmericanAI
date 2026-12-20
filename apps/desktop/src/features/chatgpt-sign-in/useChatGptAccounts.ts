import { useQuery } from "@tanstack/react-query";
import { chatgptApi } from "@/lib/api-chatgpt";
import { queryKeys } from "@/lib/events";

/** Under "accounts": every account event refreshes it. */
export const chatgptKey = [...queryKeys.accounts, "chatgpt"] as const;

export function useChatGptAccounts(enabled = true) {
  return useQuery({ queryKey: chatgptKey, queryFn: chatgptApi.accounts, enabled });
}
