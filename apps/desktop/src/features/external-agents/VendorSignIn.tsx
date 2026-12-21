/**
 * "Use your Claude account": one card that signs the owner in to a vendor's
 * own app and shows how it goes. Self-contained: place it anywhere with the
 * agent's id. The sign-in is the vendor's, on the vendor's website; this card
 * starts the vendor's app, waits, and says the result. It takes no password
 * and no code.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, ExternalLink, LogOut, RotateCw, Trash2 } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { Button, ErrorState, Spinner, Status, Switch } from "@/components/ui";
import { vendorSignInApi, type SignInVia, type VendorPage, type VendorSignInView } from "@/lib/api-vendor-sign-in";
import { queryKeys } from "@/lib/events";
import { formatDate, t, useLocale } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { SignInOffer } from "./SignInOffer";
import { accountTitle, billingText, endsText, names, notOnAccount, resultText, stageOf } from "./vendorSignInLogic";
import "./vendor-sign-in.css";

/** While a sign-in runs the card asks this often how it goes. */
const RUNNING_POLL_MS = 1500;

export interface VendorSignInProps {
  /** "claude-code", "antigravity", "copilot-cli". */
  agentId: string;
  /** Called once when a sign-in started here has worked. */
  onSignedIn?: () => void;
  /** Opens the app's own form for an API key. Without it only the vendor's website is offered. */
  onUseApiKey?: () => void;
  /** Shown instead of the link to the vendor's download page when the app is missing. Call `recheck` once it is there. */
  renderInstall?: (recheck: () => void) => ReactNode;
  /** Shown once connected while no company lets its employees use it, and always for a further account: where to choose who does. */
  employeesNote?: ReactNode;
  /** The small line under the button; without it, which app the sign-in goes through. */
  note?: string;
  /** The app has further accounts, so this one says which it is. */
  oneOfSeveral?: boolean;
}

export interface VendorSignInCardProps {
  view: VendorSignInView;
  /** An action is on its way to the backend. */
  busy?: boolean;
  onStart: (via: SignInVia) => void;
  onCancel: () => void;
  onSignOut: () => void;
  onDefault: (on: boolean) => void;
  /** For a further account only. */
  onRemove?: () => void;
  onCheck: () => void;
  onOpenPage: (page: VendorPage) => void;
  onUseApiKey?: () => void;
  renderInstall?: (recheck: () => void) => ReactNode;
  employeesNote?: ReactNode;
  note?: string;
  oneOfSeveral?: boolean;
}

/** Removing a further account: asks first, and not while someone works through it. */
function RemoveAccount({ view, busy, onRemove }: { view: VendorSignInView; busy?: boolean; onRemove: () => void }) {
  const n = names(view);
  const [asking, setAsking] = useState(false);
  const used = view.used_by.length > 0;
  return (
    <>
      <Button size="sm" variant="danger-quiet" icon={Trash2} onClick={() => setAsking(true)} disabled={busy}>
        {t("vendorSignIn.remove")}
      </Button>
      {asking && !used && (
        <ConfirmDialog
          open
          danger
          title={t("vendorSignIn.removeTitle", n)}
          confirmLabel={t("vendorSignIn.remove")}
          onClose={() => setAsking(false)}
          onConfirm={() => {
            setAsking(false);
            onRemove();
          }}
        >
          <p>{t("vendorSignIn.removeBody", n)}</p>
        </ConfirmDialog>
      )}
      {asking && used && (
        <Dialog
          open
          size="sm"
          title={t("vendorSignIn.removeUsedTitle", n)}
          onClose={() => setAsking(false)}
          footer={
            <Button variant="primary" data-autofocus onClick={() => setAsking(false)}>
              {t("common.close")}
            </Button>
          }
        >
          <p>{t("vendorSignIn.removeUsedBody", { names: view.used_by.join(", ") })}</p>
        </Dialog>
      )}
    </>
  );
}

function Running({ view, busy, onStart, onCancel }: Pick<VendorSignInCardProps, "view" | "busy" | "onStart" | "onCancel">) {
  const n = names(view);
  const inWindow = view.running?.via === "window" || !view.opens_browser;
  return (
    <>
      <div className="vendor-signin-wait" role="status">
        <Spinner label={inWindow ? t("vendorSignIn.windowTitle", n) : t("vendorSignIn.browserTitle")} />
        <div>
          <p>{inWindow ? t("vendorSignIn.windowHint") : t("vendorSignIn.browserHint", n)}</p>
          {view.name !== null && <p>{t("vendorSignIn.checkAccount", n)}</p>}
          {view.running && <p className="vendor-signin-note">{t("vendorSignIn.until", { time: formatDate(view.running.until, { timeStyle: "short" }) })}</p>}
        </div>
      </div>
      {!inWindow && (
        <div className="vendor-signin-help">
          <p>
            <strong>{t("vendorSignIn.codeHelp")}</strong> {t("vendorSignIn.codeHint", n)}
          </p>
          <Button size="sm" onClick={() => onStart("window")} disabled={busy}>
            {t("vendorSignIn.codeAction", n)}
          </Button>
        </div>
      )}
      <div className="vendor-signin-actions">
        <Button variant="ghost" onClick={onCancel} disabled={busy}>
          {t("common.cancel")}
        </Button>
      </div>
    </>
  );
}

function Connected({ view, busy, onSignOut, onDefault, onRemove, employeesNote }: Pick<VendorSignInCardProps, "view" | "busy" | "onSignOut" | "onDefault" | "onRemove" | "employeesNote">) {
  const n = names(view);
  const [asking, setAsking] = useState(false);
  const ends = endsText(view);
  return (
    <>
      <p>{billingText(view)}</p>
      {ends && <p className="vendor-signin-note">{ends}</p>}
      {view.employees_allowed && (
        <div className="vendor-signin-default">
          <Switch checked={view.default_for_new} onChange={onDefault} label={t("vendorSignIn.defaultNew")} disabled={busy} />
          <p className="vendor-signin-note">{t("vendorSignIn.defaultHint")}</p>
        </div>
      )}
      {(!view.employees_allowed || view.name !== null) && employeesNote}
      {view.can_sign_out && (
        <div className="vendor-signin-actions">
          <Button size="sm" variant="ghost" icon={LogOut} onClick={() => setAsking(true)} disabled={busy}>
            {t("vendorSignIn.signOut")}
          </Button>
          {onRemove && <RemoveAccount view={view} busy={busy} onRemove={onRemove} />}
        </div>
      )}
      {asking && (
        <ConfirmDialog
          open
          danger
          title={t("vendorSignIn.signOutTitle", view.name === null ? n : { ...n, app: accountTitle(view) })}
          confirmLabel={t("vendorSignIn.signOut")}
          onClose={() => setAsking(false)}
          onConfirm={() => {
            setAsking(false);
            onSignOut();
          }}
        >
          <p>{t(view.name === null ? "vendorSignIn.signOutBody" : "vendorSignIn.signOutBodyOne", n)}</p>
        </ConfirmDialog>
      )}
    </>
  );
}

/** The card itself, without data fetching. */
export function VendorSignInCard(props: VendorSignInCardProps) {
  const { view, busy, onStart, onCheck, onOpenPage, onUseApiKey, onRemove, renderInstall, note, oneOfSeveral } = props;
  const n = names(view);
  const stage = stageOf(view);
  const result = resultText(view);
  const offerAccount = stage === "ready" || (stage === "connected" && notOnAccount(view));
  return (
    <section className="vendor-signin" aria-label={view.name === null ? t("vendorSignIn.use", n) : accountTitle(view)}>
      {stage === "connected" && (
        <p className="vendor-signin-head">
          <strong>{accountTitle(view)}</strong>
          <Status tone="ok">{t("vendorSignIn.connected")}</Status>
        </p>
      )}
      {stage === "connected" && oneOfSeveral && view.name === null && <p className="vendor-signin-note">{t("vendorSignIn.firstAccount", n)}</p>}
      {stage === "running" && view.name !== null && (
        <p className="vendor-signin-head">
          <strong>{accountTitle(view)}</strong>
        </p>
      )}
      {stage === "running" && <Running {...props} />}
      {stage === "connected" && <Connected {...props} />}
      {stage === "not_installed" && (
        <>
          <p>{t("vendorSignIn.notInstalled", n)}</p>
          {renderInstall ? (
            renderInstall(onCheck)
          ) : (
            <div className="vendor-signin-actions">
              <Button variant="primary" icon={ExternalLink} onClick={() => onOpenPage("install")}>
                {t("vendorSignIn.getApp")}
              </Button>
              <Button icon={RotateCw} onClick={onCheck} busy={busy}>
                {t("vendorSignIn.checkAgain")}
              </Button>
            </div>
          )}
        </>
      )}
      {result && (
        <p className={result.tone === "warn" ? "vendor-signin-result is-warn" : "vendor-signin-result"} role="status">
          {result.text}
        </p>
      )}
      {offerAccount && (
        <>
          {stage === "ready" && view.account?.state === "signed_in" && (
            <p className="vendor-signin-ready">
              <Check size={14} aria-hidden /> {t("vendorSignIn.alreadySignedIn", n)}
            </p>
          )}
          <SignInOffer title={view.name === null ? t("vendorSignIn.use", n) : accountTitle(view)} line={view.name === null ? t("vendorSignIn.how", n) : `${t("vendorSignIn.how", n)} ${t("vendorSignIn.checkAccount", n)}`}>
            <Button className="vendor-signin-main" variant="primary" onClick={() => onStart(view.opens_browser ? "browser" : "window")} busy={busy}>
              {t("vendorSignIn.continue", n)}
            </Button>
          </SignInOffer>
          <p className="vendor-signin-note">
            {note ?? t("vendorSignIn.through", n)}{" "}
            <button type="button" className="link-btn" onClick={() => onOpenPage("terms")}>
              {t("vendorSignIn.terms", n)}
            </button>
          </p>
        </>
      )}
      {onRemove && stage === "ready" && <RemoveAccount view={view} busy={busy} onRemove={onRemove} />}
      {view.has_api_key_page && view.name === null && (stage === "ready" || stage === "not_installed") && (
        <div className="vendor-signin-key">
          <p>
            <strong>{t("vendorSignIn.apiTitle", n)}</strong>
          </p>
          <p className="vendor-signin-note">{t("vendorSignIn.apiNote", n)}</p>
          <div className="vendor-signin-actions">
            {onUseApiKey && (
              <Button size="sm" onClick={onUseApiKey}>
                {t("vendorSignIn.apiAdd")}
              </Button>
            )}
            <Button size="sm" variant="ghost" icon={ExternalLink} onClick={() => onOpenPage("api_key")}>
              {t("vendorSignIn.apiConsole", n)}
            </Button>
          </div>
        </div>
      )}
    </section>
  );
}

export function VendorSignIn({ agentId, onSignedIn, onUseApiKey, renderInstall, employeesNote, note, oneOfSeveral }: VendorSignInProps) {
  useLocale();
  const client = useQueryClient();
  const key = [...queryKeys.extAgents, "vendor-sign-in", agentId];
  const query = useQuery({
    queryKey: key,
    queryFn: () => vendorSignInApi.get(agentId),
    refetchInterval: (q) => (q.state.data?.running ? RUNNING_POLL_MS : false),
    // The owner comes back here from the browser or the download page.
    refetchOnWindowFocus: "always",
  });
  const view = query.data;

  const started = useRef(false);
  const running = view?.running != null;
  const last = view?.last ?? null;
  const done = useRef(onSignedIn);
  done.current = onSignedIn;
  useEffect(() => {
    if (!started.current || running || last === null) return;
    started.current = false;
    // The rest of the app lists this agent too.
    void client.invalidateQueries({ queryKey: queryKeys.extAgents });
    if (last === "signed_in") done.current?.();
  }, [client, running, last]);

  const n = view ? names(view) : { vendor: "", app: "", account: "", name: "" };
  const show = (v: VendorSignInView) => client.setQueryData(key, v);
  const fail = (title: string) => (e: Error) => toast("error", title, e.message);
  const start = useMutation({
    mutationFn: async (via: SignInVia) => {
      // Moving on to the vendor's own window: the attempt in the browser ends first.
      if (view?.running) {
        await vendorSignInApi.cancel(agentId);
        while ((await vendorSignInApi.get(agentId)).running) await new Promise((r) => setTimeout(r, 200));
      }
      return vendorSignInApi.start(agentId, via);
    },
    onSuccess: (v) => {
      started.current = true;
      show(v);
    },
    onError: fail(t("vendorSignIn.startFailed", n)),
  });
  const cancel = useMutation({ mutationFn: () => vendorSignInApi.cancel(agentId), onSuccess: show, onError: fail(t("vendorSignIn.cancelFailed", n)) });
  const signOut = useMutation({
    mutationFn: () => vendorSignInApi.signOut(agentId),
    onSuccess: (v) => {
      show(v);
      void client.invalidateQueries({ queryKey: queryKeys.extAgents });
    },
    onError: fail(t("vendorSignIn.signOutFailed", n)),
  });
  const remove = useMutation({
    mutationFn: () => vendorSignInApi.removeAccount(agentId),
    onSuccess: () => toast("success", t("vendorSignIn.removed", n)),
    onError: fail(t("vendorSignIn.removeFailed", n)),
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.extAgents }),
  });
  const setDefault = useMutation({
    mutationFn: (on: boolean) => vendorSignInApi.setDefault(on ? agentId : null),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.extAgents }),
    onError: fail(t("vendorSignIn.defaultFailed")),
  });
  const openPage = useMutation({ mutationFn: (page: VendorPage) => vendorSignInApi.openPage(view?.account_of ?? agentId, page), onError: fail(t("vendorSignIn.pageFailed")) });

  if (query.isPending) return <Spinner />;
  if (!view) return <ErrorState compact error={query.error} onRetry={() => void query.refetch()} />;
  return (
    <VendorSignInCard
      view={view}
      busy={start.isPending || cancel.isPending || signOut.isPending || remove.isPending || setDefault.isPending || (query.isFetching && !running)}
      onStart={(via) => start.mutate(via)}
      onCancel={() => cancel.mutate()}
      onSignOut={() => signOut.mutate()}
      onDefault={(on) => setDefault.mutate(on)}
      onRemove={view.account_of === null ? undefined : () => remove.mutate()}
      onCheck={() => void query.refetch()}
      onOpenPage={(page) => openPage.mutate(page)}
      onUseApiKey={onUseApiKey}
      renderInstall={renderInstall}
      employeesNote={employeesNote}
      note={note}
      oneOfSeveral={oneOfSeveral}
    />
  );
}
