/**
 * "Using ChatGPT plan" with "Manage usage", for the place where a message is
 * written or a model is chosen. Shows nothing for any other account. At a
 * limit it says so and makes "Manage usage" the main action; it gives no
 * reset time, because OpenAI does not send one.
 */
import { useMutation } from "@tanstack/react-query";
import { ExternalLink } from "lucide-react";
import { Button } from "@/components/ui";
import { chatgptApi, type ChatGptPlanAccount } from "@/lib/api-chatgpt";
import { t, useLocale } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { useChatGptAccounts } from "./useChatGptAccounts";
import "./chatgpt-sign-in.css";

export function useOpenUsage() {
  return useMutation({
    mutationFn: chatgptApi.openUsage,
    onError: (e: Error) => toast("error", t("chatgptSignIn.usageFailed"), e.message),
  });
}

/** `shared`: for an employee, also say that whoever gives them work uses the plan. */
export function PlanNote({ account, onManage, shared = false }: { account: ChatGptPlanAccount; onManage: () => void; shared?: boolean }) {
  const limited = account.state === "limit_reached";
  return (
    <p className="chatgpt-plan-note" role={limited ? "status" : undefined}>
      <span>{t(limited ? "chatgptSignIn.limitTitle" : "chatgptSignIn.using")}</span>
      {shared && <span>{t("chatgptSignIn.sharedThroughEmployee")}</span>}
      <Button size="sm" variant={limited ? "primary" : "ghost"} icon={ExternalLink} onClick={onManage}>
        {t("chatgptSignIn.manageUsage")}
      </Button>
    </p>
  );
}

/** `accountId`: the account the next message will use. `shared`: see `PlanNote`. */
export function ChatGptPlanNote({ accountId, shared = false }: { accountId: string | null; shared?: boolean }) {
  useLocale();
  const accounts = useChatGptAccounts(accountId !== null);
  const usage = useOpenUsage();
  const account = accounts.data?.find((a) => a.account_id === accountId && a.active);
  return account ? <PlanNote account={account} onManage={() => usage.mutate()} shared={shared} /> : null;
}
