/**
 * "Use your ChatGPT plan": connects the owner's own ChatGPT account with
 * OpenAI's "Sign in with ChatGPT". Self-contained: place it anywhere. The
 * sign-in happens on OpenAI's website in the browser; this card takes no
 * password, code or key. It says what OpenAI answers and promises nothing
 * about which plans work.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { ExternalLink, LogOut } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Button, ErrorState, Skeleton, Spinner, Status, Switch, type Tone } from "@/components/ui";
import { api } from "@/lib/api";
import { chatgptApi, type ChatGptPlanAccount, type ChatGptPlanState } from "@/lib/api-chatgpt";
import { queryKeys } from "@/lib/events";
import { t, useLocale } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { useOpenUsage } from "./ChatGptPlanNote";
import { chatgptKey, useChatGptAccounts } from "./useChatGptAccounts";
import { SignInOffer } from "@/features/external-agents/SignInOffer";
import "@/features/external-agents/vendor-sign-in.css";
import "./chatgpt-sign-in.css";

export interface ChatGptSignInProps {
  /** Only the sign-in and its result, without the settings (first run). */
  compact?: boolean;
  /** Called once when a sign-in started here has connected the plan. */
  onConnected?: (accountId: string) => void;
}

export interface CardProps {
  accounts: ChatGptPlanAccount[];
  compact?: boolean;
  /** The browser is open and the sign-in is not finished. */
  waiting?: boolean;
  busy?: boolean;
  /** Why the last sign-in from this card did not work, in plain words. */
  problem?: string | null;
  /** `null`: a new sign-in. */
  onSignIn: (accountId: string | null) => void;
  onCancel: () => void;
  onSignOut: (accountId: string) => void;
  onUse: (accountId: string) => void;
  onBackground: (accountId: string, allowed: boolean) => void;
  onManage: () => void;
}

const STATE: Record<ChatGptPlanState, { tone: Tone; label: string; hint: string }> = {
  ready: { tone: "ok", label: "chatgptSignIn.connected", hint: "chatgptSignIn.using" },
  plan_not_allowed: { tone: "warn", label: "chatgptSignIn.notAllowed", hint: "chatgptSignIn.notAllowedHint" },
  signed_out: { tone: "neutral", label: "chatgptSignIn.signedOut", hint: "chatgptSignIn.signedOutHint" },
  not_eligible: { tone: "danger", label: "chatgptSignIn.notEligible", hint: "chatgptSignIn.notEligibleHint" },
  limit_reached: { tone: "warn", label: "chatgptSignIn.limitTitle", hint: "chatgptSignIn.limitHint" },
  problem: { tone: "warn", label: "chatgptSignIn.problem", hint: "chatgptSignIn.problemHint" },
};

const nameOf = (a: ChatGptPlanAccount) => a.email ?? t("chatgptSignIn.account");
const needsSignIn = (a: ChatGptPlanAccount) => a.state === "signed_out" || a.state === "plan_not_allowed";

function Current({ account: a, compact, busy, onSignIn, onSignOut, onBackground, onManage }: { account: ChatGptPlanAccount } & CardProps) {
  const [leaving, setLeaving] = useState(false);
  const s = STATE[a.state];
  return (
    <>
      <p className="vendor-signin-head">
        <strong>{nameOf(a)}</strong>
        <Status tone={s.tone}>{t(s.label)}</Status>
      </p>
      <p>{t(s.hint)}</p>
      {needsSignIn(a) ? (
        <Button className="vendor-signin-main chatgpt-continue" variant="primary" onClick={() => onSignIn(a.account_id)} busy={busy}>
          {t("chatgptSignIn.continue")}
        </Button>
      ) : (
        <div className="vendor-signin-actions">
          <Button size="sm" variant={a.state === "limit_reached" ? "primary" : "secondary"} icon={ExternalLink} onClick={onManage}>
            {t("chatgptSignIn.manageUsage")}
          </Button>
          {!compact && (
            <Button size="sm" variant="ghost" icon={LogOut} onClick={() => setLeaving(true)} disabled={busy}>
              {t("chatgptSignIn.signOut")}
            </Button>
          )}
        </div>
      )}
      {!compact && !needsSignIn(a) && (
        <div className="chatgpt-consent">
          <Switch checked={a.background_use} onChange={(on) => onBackground(a.account_id, on)} label={t("chatgptSignIn.background")} disabled={busy} />
          <p className="vendor-signin-note">{t("chatgptSignIn.backgroundHint")}</p>
        </div>
      )}
      {leaving && (
        <ConfirmDialog
          open
          danger
          title={t("chatgptSignIn.signOutTitle")}
          confirmLabel={t("chatgptSignIn.signOut")}
          onClose={() => setLeaving(false)}
          onConfirm={() => {
            setLeaving(false);
            onSignOut(a.account_id);
          }}
        >
          <p>{t("chatgptSignIn.signOutBody")}</p>
        </ConfirmDialog>
      )}
    </>
  );
}

/** The card itself, without data fetching. */
export function ChatGptCard(props: CardProps) {
  const { accounts, compact, waiting, busy, problem, onSignIn, onCancel, onUse } = props;
  const current = accounts.find((a) => a.active) ?? (accounts.length === 1 ? accounts[0] : undefined);
  const others = accounts.filter((a) => a !== current);
  return (
    <section className="vendor-signin" aria-label={t("chatgptSignIn.title")}>
      {waiting ? (
        <>
          <div className="vendor-signin-wait" role="status">
            <Spinner label={t("chatgptSignIn.waiting")} />
            <p>{t("chatgptSignIn.waitingHint")}</p>
          </div>
          <Button variant="ghost" onClick={onCancel}>
            {t("common.cancel")}
          </Button>
        </>
      ) : (
        <>
          {current && <Current {...props} account={current} />}
          {problem && (
            <p className="vendor-signin-result is-warn" role="status">
              {problem}
            </p>
          )}
          {!current && (
            <>
              <SignInOffer title={t("chatgptSignIn.title")} line={t("chatgptSignIn.how")}>
                <Button className="vendor-signin-main chatgpt-continue" variant="primary" onClick={() => onSignIn(null)} busy={busy}>
                  {t("chatgptSignIn.continue")}
                </Button>
              </SignInOffer>
              <p className="vendor-signin-note">{t("chatgptSignIn.plans")}</p>
            </>
          )}
          {!compact && accounts.length > 0 && (
            <div className="chatgpt-others">
              {others.map((a) => (
                <p key={a.account_id} className="chatgpt-other">
                  <span>{nameOf(a)}</span>
                  <Button size="sm" onClick={() => (needsSignIn(a) ? onSignIn : onUse)(a.account_id)} disabled={busy}>
                    {t(needsSignIn(a) ? "chatgptSignIn.signInAgain" : "chatgptSignIn.useThis")}
                  </Button>
                </p>
              ))}
              <Button size="sm" variant="ghost" onClick={() => onSignIn(null)} disabled={busy}>
                {t("chatgptSignIn.another")}
              </Button>
              <p className="vendor-signin-note">{t("chatgptSignIn.oneAtATime")}</p>
            </div>
          )}
        </>
      )}
    </section>
  );
}

export function ChatGptSignIn({ compact, onConnected }: ChatGptSignInProps) {
  useLocale();
  const client = useQueryClient();
  const accounts = useChatGptAccounts();
  const usage = useOpenUsage();
  const [problem, setProblem] = useState<string | null>(null);

  const refresh = () => client.invalidateQueries({ queryKey: queryKeys.accounts });
  const fail = (title: string) => (e: Error) => toast("error", title, e.message);

  const signIn = useMutation({
    mutationFn: (accountId: string | null) => chatgptApi.signIn(accountId, { title: t("chatgptSignIn.pageTitle"), body: t("chatgptSignIn.pageBody") }),
    onMutate: () => setProblem(null),
    onSuccess: async (done) => {
      if (done.models_problem) setProblem(t("chatgptSignIn.modelsProblem", { reason: done.models_problem }));
      await refresh();
      const now = client.getQueryData<ChatGptPlanAccount[]>(chatgptKey);
      if (now?.some((a) => a.account_id === done.account_id && a.active)) onConnected?.(done.account_id);
    },
    onError: (e: Error) => setProblem(t("chatgptSignIn.notConnected", { reason: e.message })),
  });
  const cancel = useMutation({ mutationFn: chatgptApi.cancel });
  const signOut = useMutation({
    mutationFn: chatgptApi.signOut,
    onSuccess: (r) => {
      if (!r.confirmed_by_openai) setProblem(t("chatgptSignIn.signOutUnconfirmed"));
    },
    onError: fail(t("chatgptSignIn.signOutFailed")),
    onSettled: refresh,
  });
  const use = useMutation({
    mutationFn: (id: string) => api.accountUpdate(id, { enabled: true }),
    onError: fail(t("chatgptSignIn.changeFailed")),
    onSettled: refresh,
  });
  const background = useMutation({
    mutationFn: ({ id, allowed }: { id: string; allowed: boolean }) => chatgptApi.setBackgroundUse(id, allowed),
    onError: fail(t("chatgptSignIn.changeFailed")),
    onSettled: refresh,
  });
  const welcome = useMutation({ mutationFn: chatgptApi.welcomeSeen, onSettled: refresh });

  if (accounts.isPending) return <Skeleton />;
  if (accounts.isError) return <ErrorState error={accounts.error} title={t("chatgptSignIn.loadFailed")} onRetry={() => void accounts.refetch()} compact />;
  const fresh = accounts.data.find((a) => a.show_welcome && a.state === "ready");
  return (
    <>
      <ChatGptCard
        accounts={accounts.data}
        compact={compact}
        waiting={signIn.isPending}
        busy={signOut.isPending || use.isPending || background.isPending}
        problem={problem}
        onSignIn={(id) => signIn.mutate(id)}
        onCancel={() => cancel.mutate()}
        onSignOut={(id) => signOut.mutate(id)}
        onUse={(id) => use.mutate(id)}
        onBackground={(id, allowed) => background.mutate({ id, allowed })}
        onManage={() => usage.mutate()}
      />
      {fresh && !signIn.isPending && !welcome.isPending && (
        <Dialog
          open
          size="sm"
          title={t("chatgptSignIn.welcomeTitle")}
          onClose={() => welcome.mutate(fresh.account_id)}
          footer={
            <Button variant="primary" data-autofocus onClick={() => welcome.mutate(fresh.account_id)}>
              {t("chatgptSignIn.gotIt")}
            </Button>
          }
        >
          <p>{t("chatgptSignIn.welcomeBody")}</p>
        </Dialog>
      )}
    </>
  );
}
