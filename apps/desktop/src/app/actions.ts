/** Cross-screen actions, shared by the command palette, shortcuts and buttons. */
import { useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { useNavigate } from "react-router";
import { api, toAppError, type ModelEntry, type ProviderAccount } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { isSelectable } from "@/lib/models";
import { toast } from "@/lib/toast";
import { t } from "@/lib/i18n";
import { CHAT_PATH } from "./nav";

/** Name given to the offline demo account. */
export const MOCK_ACCOUNT_NAME = "Offline mock";

export function useAppActions() {
  const client = useQueryClient();
  const navigate = useNavigate();

  /** The people list, to pick whom to write to. */
  const writeToSomeone = useCallback(() => void navigate(`${CHAT_PATH}?people=1`), [navigate]);

  /** Start a model chat on the most recently used model that is still selectable, and open it. */
  const newConversation = useCallback(async () => {
    try {
      const [conversations, models] = await Promise.all([
        client.fetchQuery({ queryKey: queryKeys.conversationList, queryFn: api.conversationsList }),
        client.fetchQuery({ queryKey: queryKeys.models, queryFn: () => api.modelsList() }),
      ]);
      const selectable = models.filter(isSelectable);
      const last = conversations.find((c) => selectable.some((m) => m.account_id === c.account_id && m.info.model_id === c.model_id));
      const fallback: ModelEntry | undefined = selectable[0];
      const created = await api.conversationCreate({
        account_id: last?.account_id ?? fallback?.account_id ?? null,
        model_id: last?.model_id ?? fallback?.info.model_id ?? null,
      });
      await client.invalidateQueries({ queryKey: queryKeys.conversationList });
      navigate(`/workspace/${created.id}`);
    } catch (e) {
      toast("error", t("app.startConversationFailed"), toAppError(e).message);
    }
  }, [client, navigate]);

  /** Re-list models on every enabled account. Each account is also connection-tested by this. */
  const discoverAll = useCallback(async () => {
    let accounts: ProviderAccount[];
    try {
      accounts = (await client.fetchQuery({ queryKey: queryKeys.accounts, queryFn: api.accountsList })).filter((a) => a.enabled);
    } catch (e) {
      toast("error", t("app.readAccountsFailed"), toAppError(e).message);
      return;
    }
    if (accounts.length === 0) {
      toast("info", t("app.noEnabledAccounts"), t("app.noEnabledAccountsDetail"));
      return;
    }
    const results = await Promise.allSettled(accounts.map((a) => api.modelsDiscover(a.id)));
    let found = 0;
    const failed: string[] = [];
    results.forEach((r, i) => {
      if (r.status === "fulfilled") found += r.value.models_found;
      else failed.push(`${accounts[i]?.display_name}: ${failureCopy(toAppError(r.reason).providerKind).title}`);
    });
    if (failed.length === 0) toast("success", t("app.discovered", { count: found }), t("app.acrossAccounts", { count: accounts.length }));
    else toast("error", t("app.discoveryFailed", { count: failed.length }), failed.join(" · "));
  }, [client]);

  /** Add the in-process mock provider and list its models: a working setup with no key and no network. */
  const addMockAccount = useCallback(async () => {
    try {
      const account = await api.accountAdd({ provider: "mock", display_name: MOCK_ACCOUNT_NAME });
      const report = await api.modelsDiscover(account.id);
      toast("success", t("app.mockAdded"), t("app.mockAddedDetail", { count: report.models_found }));
    } catch (e) {
      toast("error", t("app.mockAddFailed"), toAppError(e).message);
    }
  }, []);

  const openAddAccount = useCallback(() => navigate("/connections?add=1"), [navigate]);

  return { writeToSomeone, newConversation, discoverAll, addMockAccount, openAddAccount };
}
