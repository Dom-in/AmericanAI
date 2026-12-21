import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Smartphone } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Field, Panel, Skeleton, Status, type Tone } from "@/components/ui";
import { phoneLinkApi, type LinkStatus, type PairingCode, type PhoneLinkApi, type PhoneLinkStatus } from "@/lib/api-ownerlink";
import { formatDateTime, formatUntil } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useSessionState } from "@/lib/queries";
import { toast } from "@/lib/toast";

const KEY = ["phone-link"] as const;
const EVENTS_KEY = ["phone-link-events"] as const;
const TONE: Record<LinkStatus, Tone> = { not_set_up: "neutral", paired: "ok", paused: "warn", error: "danger" };

/** Telegram phone approvals: set up, pair, pause, unpair or turn off, with the real link state. */
export function PhoneLinkPanel({ api = phoneLinkApi }: { api?: PhoneLinkApi }) {
  const client = useQueryClient();
  const status = useQuery({
    queryKey: KEY,
    queryFn: api.status,
    retry: false,
    // While a code is live, watch for the phone redeeming it.
    refetchInterval: (q) => (q.state.data?.pairing_active ? 3000 : false),
  });
  const events = useQuery({ queryKey: EVENTS_KEY, queryFn: () => api.events(20), retry: false, enabled: status.data?.enabled === true });
  const [settingUp, setSettingUp] = useState(false);
  const [code, setCode] = useState<PairingCode | null>(null);
  const [turningOff, setTurningOff] = useState(false);
  const done = (s: PhoneLinkStatus) => {
    client.setQueryData(KEY, s);
    void client.invalidateQueries({ queryKey: EVENTS_KEY });
  };
  const act = useMutation({
    mutationFn: (run: () => Promise<PhoneLinkStatus>) => run(),
    onSuccess: done,
    onError: (e) => toast("error", t("phoneLink.actionFailed"), failText(e)),
  });
  const pair = useMutation({
    mutationFn: api.pair,
    onSuccess: (c) => {
      setCode(c);
      void client.invalidateQueries({ queryKey: KEY });
    },
    onError: (e) => toast("error", t("phoneLink.actionFailed"), failText(e)),
  });

  // Whoever pairs decides as the owner, so the backend lets only the owner set it up.
  const role = useSessionState().data?.user?.role;
  const ownerOnly = role !== undefined && role !== "owner";
  const s = status.data;
  const title = t("phoneLink.title");
  if (status.error)
    return (
      <Panel title={title}>
        <LoadProblem compact error={status.error} title={t("phoneLink.loadFailed")} onRetry={() => void status.refetch()} />
      </Panel>
    );
  if (!s)
    return (
      <Panel title={title}>
        <Skeleton lines={2} />
      </Panel>
    );

  const busy = act.isPending || pair.isPending;
  return (
    <Panel title={title}>
      <div className="stack">
        <p>
          <Status tone={TONE[s.status]}>{t(`phoneLink.status.${s.status}`)}</Status> {t("phoneLink.lead")}
        </p>
        {s.last_error && <p className="field-error">{t("phoneLink.lastError", { error: s.last_error })}</p>}
        {s.pairing_burnt_at && !s.paired && <p className="field-error">{t("phoneLink.burnt", { at: formatDateTime(s.pairing_burnt_at) })}</p>}
        {s.pairing_active && s.pairing_expires_at && <p className="muted">{t("phoneLink.pairingLive", { until: formatUntil(s.pairing_expires_at) })}</p>}
        {s.paired && (
          <dl className="dl">
            <dt>{t("phoneLink.fingerprint")}</dt>
            <dd className="mono">{s.sender_fingerprint ?? "-"}</dd>
            {s.paired_at && (
              <>
                <dt>{t("phoneLink.pairedAt")}</dt>
                <dd>{formatDateTime(s.paired_at)}</dd>
              </>
            )}
            <dt>{t("phoneLink.queued")}</dt>
            <dd>{s.queued_messages}</dd>
          </dl>
        )}
        {ownerOnly && <p className="muted">{t("phoneLink.ownerOnly")}</p>}
        <div className="toolbar">
          {ownerOnly ? (
            s.enabled &&
            !s.paused && (
              <Button variant="ghost" disabled={busy} onClick={() => act.mutate(api.pause)}>
                {t("phoneLink.pause")}
              </Button>
            )
          ) : !s.enabled ? (
            <Button variant="primary" icon={Smartphone} onClick={() => setSettingUp(true)}>
              {t("phoneLink.setUp")}
            </Button>
          ) : (
            <>
              <Button variant={s.paired ? "ghost" : "primary"} busy={pair.isPending} disabled={busy} onClick={() => pair.mutate()}>
                {s.paired ? t("phoneLink.repair") : t("phoneLink.pair")}
              </Button>
              {s.pairing_active && (
                <Button variant="ghost" disabled={busy} onClick={() => act.mutate(api.cancelPairing)}>
                  {t("phoneLink.cancelPairing")}
                </Button>
              )}
              {s.paired && s.status === "paired" && (
                <Button disabled={busy} onClick={() => act.mutate(api.test)}>
                  {t("phoneLink.test")}
                </Button>
              )}
              {s.paused || s.status === "error" ? (
                <Button disabled={busy} onClick={() => act.mutate(api.resume)}>
                  {t("phoneLink.resume")}
                </Button>
              ) : (
                <Button variant="ghost" disabled={busy} onClick={() => act.mutate(api.pause)}>
                  {t("phoneLink.pause")}
                </Button>
              )}
              {s.paired && (
                <Button variant="ghost" disabled={busy} onClick={() => act.mutate(api.unpair)}>
                  {t("phoneLink.unpair")}
                </Button>
              )}
              <Button variant="danger" disabled={busy} onClick={() => setTurningOff(true)}>
                {t("phoneLink.turnOff")}
              </Button>
            </>
          )}
        </div>
        {s.enabled && events.data && events.data.length > 0 && (
          <details>
            <summary>{t("phoneLink.events")}</summary>
            <ul className="stack">
              {events.data.map((e, i) => (
                <li key={`${e.at}-${i}`}>
                  <span className="muted">{formatDateTime(e.at)}</span> {e.detail}
                </li>
              ))}
            </ul>
          </details>
        )}
      </div>
      <SetupDialog open={settingUp} api={api} onClose={() => setSettingUp(false)} onDone={done} />
      <Dialog
        open={code !== null}
        onClose={() => setCode(null)}
        title={t("phoneLink.codeTitle")}
        description={t("phoneLink.codeDesc")}
        footer={
          <Button variant="primary" onClick={() => setCode(null)}>
            {t("common.close")}
          </Button>
        }
      >
        {code && (
          <div className="stack">
            <p className="mono selectable recovery-code">{code.code}</p>
            <p className="muted">{t("phoneLink.codeExpires", { until: formatUntil(code.expires_at) })}</p>
          </div>
        )}
      </Dialog>
      <Dialog
        open={turningOff}
        onClose={() => setTurningOff(false)}
        title={t("phoneLink.turnOffTitle")}
        footer={
          <>
            <Button variant="ghost" onClick={() => setTurningOff(false)}>
              {t("common.cancel")}
            </Button>
            <Button
              variant="danger"
              busy={act.isPending}
              onClick={() => act.mutate(() => api.disable(true), { onSuccess: () => setTurningOff(false) })}
            >
              {t("phoneLink.turnOff")}
            </Button>
          </>
        }
      >
        <p>{t("phoneLink.turnOffBody")}</p>
      </Dialog>
    </Panel>
  );
}

function SetupDialog({ open, api, onClose, onDone }: { open: boolean; api: PhoneLinkApi; onClose: () => void; onDone: (s: PhoneLinkStatus) => void }) {
  const [token, setToken] = useState("");
  const setup = useMutation({
    mutationFn: () => api.setup(token),
    onSuccess: (s) => {
      setToken("");
      onDone(s);
      onClose();
    },
  });
  const close = () => {
    if (setup.isPending) return;
    setToken("");
    setup.reset();
    onClose();
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (token.trim() !== "") setup.mutate();
  };
  return (
    <Dialog
      open={open}
      onClose={close}
      title={t("phoneLink.setUpTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="phone-link-setup" busy={setup.isPending} disabled={token.trim() === ""}>
            {t("phoneLink.connect")}
          </Button>
        </>
      }
    >
      <form id="phone-link-setup" className="form" onSubmit={submit} noValidate>
        <ol className="stack">
          <li>{t("phoneLink.step1")}</li>
          <li>{t("phoneLink.step2")}</li>
          <li>{t("phoneLink.step3")}</li>
        </ol>
        <Field label={t("phoneLink.token")} hint={t("phoneLink.tokenHint")} error={setup.error ? failText(setup.error) : null}>
          {(p) => <input className="input" type="password" autoComplete="off" spellCheck={false} value={token} onChange={(e) => setToken(e.target.value)} {...p} />}
        </Field>
      </form>
    </Dialog>
  );
}
