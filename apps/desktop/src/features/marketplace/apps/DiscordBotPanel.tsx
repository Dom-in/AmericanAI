import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Field, Panel, Skeleton, Status, Switch, type Tone } from "@/components/ui";
import { discordApi, type DiscordApi, type DiscordStatus } from "@/lib/api-discord";
import type { PairingCode } from "@/lib/api-ownerlink";
import { formatDateTime, formatUntil } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useSessionState } from "@/lib/queries";
import { toast } from "@/lib/toast";

const KEY = ["discord-bot"] as const;
const EVENTS_KEY = ["discord-bot-events"] as const;
const PORTAL = "https://discord.com/developers/applications";

/** What to write to the bot. The words are fixed; only the explanations are translated. */
const COMMANDS = [
  ["ask Ada when do we ship?", "ask"],
  ["status", "status"],
  ["tasks", "tasks"],
  ["new task: write the release notes", "newTask"],
  ["new task for Ada: tidy the notes", "newTaskFor"],
  ["pause Ada", "pause"],
  ["stop", "stop"],
] as const;
/** Only for the account chosen for approvals. */
const APPROVAL_COMMANDS = [
  ["approve K7QX-2MPA", "approve"],
  ["deny K7QX-2MPA", "deny"],
] as const;

type State = "error" | "paused" | "addPerson" | "pair" | "online" | "offline";
const TONE: Record<State, Tone> = { error: "danger", paused: "warn", addPerson: "neutral", pair: "neutral", online: "ok", offline: "warn" };

/** The one thing to know now: what is wrong, or what to do next. */
export function discordState(s: DiscordStatus): State {
  if (s.last_error) return "error";
  if (s.paused) return "paused";
  if (s.people.length === 0) return "addPerson";
  if (!s.people.some((p) => p.paired_at)) return "pair";
  return s.online ? "online" : "offline";
}

type Act = (run: () => Promise<DiscordStatus>, after?: () => void) => void;

/** The owner's Discord bot: set up, who may write, where, pause and turn off. */
export function DiscordBotPanel({ api = discordApi }: { api?: DiscordApi }) {
  const client = useQueryClient();
  // The connection and the pairing change without a click here.
  const status = useQuery({ queryKey: KEY, queryFn: api.status, retry: false, refetchInterval: (q) => (q.state.data?.enabled ? 3000 : false) });
  const events = useQuery({ queryKey: EVENTS_KEY, queryFn: () => api.events(20), retry: false, enabled: status.data?.enabled === true });
  const [turningOff, setTurningOff] = useState(false);
  const change = useMutation({
    mutationFn: (run: () => Promise<DiscordStatus>) => run(),
    onSuccess: (s) => {
      client.setQueryData(KEY, s);
      void client.invalidateQueries({ queryKey: EVENTS_KEY });
    },
    onError: (e) => toast("error", t("discordBot.actionFailed"), failText(e)),
  });
  const act: Act = (run, after) => change.mutate(run, { onSuccess: after });
  // Everybody on the list acts as the owner, so the backend lets only the owner change it.
  const role = useSessionState().data?.user?.role;
  const owner = role === undefined || role === "owner";

  const s = status.data;
  const title = t("discordBot.title");
  if (status.error)
    return (
      <Panel title={title}>
        <LoadProblem compact error={status.error} title={t("discordBot.loadFailed")} onRetry={() => void status.refetch()} />
      </Panel>
    );
  if (!s)
    return (
      <Panel title={title}>
        <Skeleton lines={3} />
      </Panel>
    );
  if (!s.enabled && !owner)
    return (
      <Panel title={title}>
        <p>{t("discordBot.lead")}</p>
        <p className="muted">{t("discordBot.ownerOnly")}</p>
      </Panel>
    );
  if (!s.enabled) return <SetUp api={api} onDone={(next) => client.setQueryData(KEY, next)} />;

  const state = discordState(s);
  const busy = change.isPending;
  return (
    <Panel title={title}>
      <div className="stack">
        <p>
          <Status tone={TONE[state]}>{t(`discordBot.state.${state}`)}</Status> {s.bot?.name}
        </p>
        {s.last_error && <p className="field-error">{t("discordBot.lastError", { error: s.last_error })}</p>}
        {s.bot?.is_public && (
          <div className="market-warning">
            <p>{t("discordBot.publicWarning")}</p>
          </div>
        )}
        {!owner && <p className="muted">{t("discordBot.ownerOnly")}</p>}
        <People s={s} api={api} act={act} busy={busy} owner={owner} />
        <Channels s={s} api={api} act={act} busy={busy} owner={owner} />
        <Approvals s={s} api={api} act={act} busy={busy} owner={owner} />
        <h3>{t("discordBot.commands")}</h3>
        <CommandList approvals={s.approver !== null} />
        <div className="toolbar">
          {s.paused || s.last_error ? (
            owner && (
              <Button variant="primary" disabled={busy} onClick={() => act(api.resume)}>
                {t("discordBot.resume")}
              </Button>
            )
          ) : (
            <Button disabled={busy} onClick={() => act(api.pause)}>
              {t("discordBot.pause")}
            </Button>
          )}
          {owner && (
            <Button variant="danger" disabled={busy} onClick={() => setTurningOff(true)}>
              {t("discordBot.turnOff")}
            </Button>
          )}
        </div>
        {events.data && events.data.length > 0 && (
          <details>
            <summary>{t("discordBot.events")}</summary>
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
      <Dialog
        open={turningOff}
        onClose={() => setTurningOff(false)}
        title={t("discordBot.turnOffTitle")}
        footer={
          <>
            <Button variant="ghost" onClick={() => setTurningOff(false)}>
              {t("common.cancel")}
            </Button>
            <Button variant="danger" busy={busy} onClick={() => act(() => api.disable(true), () => setTurningOff(false))}>
              {t("discordBot.turnOff")}
            </Button>
          </>
        }
      >
        <p>{t("discordBot.turnOffBody")}</p>
      </Dialog>
    </Panel>
  );
}

function CommandList({ approvals }: { approvals: boolean }) {
  const shown = approvals ? [...COMMANDS, ...APPROVAL_COMMANDS] : COMMANDS;
  return (
    <ul className="plain-list">
      {shown.map(([words, key]) => (
        <li key={key}>
          <code className="selectable">{words}</code> <span className="muted">{t(`discordBot.command.${key}`)}</span>
        </li>
      ))}
    </ul>
  );
}

function SetUp({ api, onDone }: { api: DiscordApi; onDone: (s: DiscordStatus) => void }) {
  const [token, setToken] = useState("");
  const setup = useMutation({
    mutationFn: () => api.setup(token),
    onSuccess: (s) => {
      setToken("");
      onDone(s);
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (token.trim() !== "") setup.mutate();
  };
  return (
    <Panel title={t("discordBot.setUpTitle")}>
      <form className="form" onSubmit={submit} noValidate>
        <p>{t("discordBot.lead")}</p>
        <p className="muted">{t("discordBot.untested")}</p>
        <ol className="market-steps">
          <li>
            {t("discordBot.step1")}{" "}
            <a href={PORTAL} target="_blank" rel="noreferrer noopener">
              {t("discordBot.openPortal")}
            </a>
          </li>
          <li>{t("discordBot.step2")}</li>
          <li>{t("discordBot.step3")}</li>
          <li>{t("discordBot.step4")}</li>
        </ol>
        <Field label={t("discordBot.token")} hint={t("discordBot.tokenHint")} error={setup.error ? failText(setup.error) : null}>
          {(p) => <input className="input" type="password" autoComplete="off" spellCheck={false} value={token} onChange={(e) => setToken(e.target.value)} {...p} />}
        </Field>
        <div className="toolbar">
          <Button variant="primary" type="submit" busy={setup.isPending} disabled={token.trim() === ""}>
            {t("discordBot.connect")}
          </Button>
        </div>
      </form>
    </Panel>
  );
}

interface PartProps {
  s: DiscordStatus;
  api: DiscordApi;
  act: Act;
  busy: boolean;
  /** Only the owner may change who is heard or where answers go. */
  owner: boolean;
}

/** Who may write to the bot. Everybody else gets no answer. */
function People({ s, api, act, busy, owner }: PartProps) {
  const client = useQueryClient();
  const [id, setId] = useState("");
  const [label, setLabel] = useState("");
  const [code, setCode] = useState<PairingCode | null>(null);
  const pair = useMutation({
    mutationFn: api.pair,
    onSuccess: (c) => {
      setCode(c);
      void client.invalidateQueries({ queryKey: KEY });
    },
    onError: (e) => toast("error", t("discordBot.actionFailed"), failText(e)),
  });
  const add = (e: FormEvent) => {
    e.preventDefault();
    act(
      () => api.addPerson(id.trim(), label.trim()),
      () => {
        setId("");
        setLabel("");
      },
    );
  };
  const waiting = owner && s.people.some((p) => !p.paired_at);
  return (
    <section className="stack">
      <h3>{t("discordBot.people")}</h3>
      <p className="muted">{t("discordBot.peopleNote")}</p>
      {s.people.length > 0 && (
        <ul className="plain-list">
          {s.people.map((p) => (
            <li key={p.user_id} className="toolbar">
              {p.label && <strong>{p.label}</strong>}
              <span className="mono selectable">{p.user_id}</span>
              <Status tone={p.paired_at ? "ok" : "warn"}>{t(p.paired_at ? "discordBot.paired" : "discordBot.notPaired")}</Status>
              {owner && (
                <Button variant="ghost" size="sm" disabled={busy} onClick={() => act(() => api.removePerson(p.user_id))}>
                  {t("discordBot.remove")}
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
      {waiting && (
        <div className="toolbar">
          <Button variant="primary" busy={pair.isPending} disabled={busy || pair.isPending} onClick={() => pair.mutate()}>
            {t("discordBot.pair")}
          </Button>
          {s.pairing_active && (
            <Button variant="ghost" disabled={busy} onClick={() => act(api.cancelPairing)}>
              {t("discordBot.cancelPairing")}
            </Button>
          )}
        </div>
      )}
      {s.pairing_active && s.pairing_expires_at && <p className="muted">{t("discordBot.codeLive", { until: formatUntil(s.pairing_expires_at) })}</p>}
      {s.pairing_burnt_at && !s.pairing_active && waiting && <p className="field-error">{t("discordBot.burnt", { at: formatDateTime(s.pairing_burnt_at) })}</p>}
      {owner && (
        <form className="form" onSubmit={add} noValidate>
          <div className="form-row">
            <Field label={t("discordBot.userId")} hint={t("discordBot.userIdHint")}>
              {(p) => <input className="input" inputMode="numeric" autoComplete="off" value={id} onChange={(e) => setId(e.target.value)} {...p} />}
            </Field>
            <Field label={t("discordBot.label")} optional>
              {(p) => <input className="input" maxLength={60} autoComplete="off" value={label} onChange={(e) => setLabel(e.target.value)} {...p} />}
            </Field>
          </div>
          <div className="toolbar">
            <Button variant={s.people.length === 0 ? "primary" : "secondary"} type="submit" disabled={busy || id.trim() === ""}>
              {t("discordBot.addPerson")}
            </Button>
          </div>
        </form>
      )}
      <Dialog
        open={code !== null}
        onClose={() => setCode(null)}
        title={t("discordBot.codeTitle")}
        description={t("discordBot.codeDesc")}
        footer={
          <Button variant="primary" onClick={() => setCode(null)}>
            {t("common.close")}
          </Button>
        }
      >
        {code && (
          <div className="stack">
            <p className="mono selectable recovery-code">{code.code}</p>
            <p className="muted">{t("discordBot.codeExpires", { until: formatUntil(code.expires_at) })}</p>
          </div>
        )}
      </Dialog>
    </section>
  );
}

/**
 * Approving from Discord: off until the owner picks one confirmed account. Anyone may switch it off;
 * only the owner may switch it on, and it moves when another account is picked.
 */
function Approvals({ s, api, act, busy, owner }: PartProps) {
  const confirmed = s.people.filter((p) => p.paired_at);
  if (confirmed.length === 0) return null;
  return (
    <section className="stack">
      <h3>{t("discordBot.approvals")}</h3>
      <p className="muted">{t("discordBot.approvalsNote")}</p>
      <ul className="plain-list">
        {confirmed.map((p) => {
          const on = s.approver === p.user_id;
          return (
            <li key={p.user_id}>
              <Switch checked={on} disabled={busy || (!owner && !on)} label={t("discordBot.approves", { name: p.label || p.user_id })} onChange={(next) => act(() => api.setApprover(next ? p.user_id : null))} />
            </li>
          );
        })}
      </ul>
      <p className="muted">{t(s.approver ? "discordBot.approvalsOn" : "discordBot.approvalsOff")}</p>
    </section>
  );
}

/** Server channels where the bot may be mentioned. Optional. */
function Channels({ s, api, act, busy, owner }: PartProps) {
  const [id, setId] = useState("");
  const add = (e: FormEvent) => {
    e.preventDefault();
    act(
      () => api.addChannel(id.trim()),
      () => setId(""),
    );
  };
  return (
    <section className="stack">
      <h3>{t("discordBot.channels")}</h3>
      <p className="muted">
        {t("discordBot.channelsNote")}{" "}
        {owner && s.invite_url && (
          <a href={s.invite_url} target="_blank" rel="noreferrer noopener">
            {t("discordBot.invite")}
          </a>
        )}
      </p>
      {s.channels.length > 0 && (
        <ul className="plain-list">
          {s.channels.map((c) => (
            <li key={c.channel_id}>
              <div className="toolbar">
                <strong>#{c.name}</strong>
                {/* Anyone may keep answers out of a channel; only the owner may let them in. */}
                <Switch checked={c.details} disabled={busy || (!owner && !c.details)} label={t("discordBot.details")} onChange={(on) => act(() => api.setDetails(c.channel_id, on))} />
                {owner && (
                  <Button variant="ghost" size="sm" disabled={busy} onClick={() => act(() => api.removeChannel(c.channel_id))}>
                    {t("discordBot.remove")}
                  </Button>
                )}
              </div>
              <p className="muted">{t(c.details ? "discordBot.detailsOn" : "discordBot.detailsOff")}</p>
            </li>
          ))}
        </ul>
      )}
      {owner && (
        <form className="form" onSubmit={add} noValidate>
          <Field label={t("discordBot.channelId")} hint={t("discordBot.channelIdHint")}>
            {(p) => <input className="input" inputMode="numeric" autoComplete="off" value={id} onChange={(e) => setId(e.target.value)} {...p} />}
          </Field>
          <div className="toolbar">
            <Button type="submit" disabled={busy || id.trim() === ""}>
              {t("discordBot.addChannel")}
            </Button>
          </div>
        </form>
      )}
    </section>
  );
}
