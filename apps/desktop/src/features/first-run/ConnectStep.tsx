/**
 * Step 1, "Connect an AI". Accounts first, then what was found on this
 * computer, a key last; three ways are shown and the rest open on request.
 * One click connects. Each way says what it costs.
 */
import { Cpu, Eye, Hourglass, KeyRound, Search, Sparkles } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Button, Spinner } from "@/components/ui";
import type { LocalProbe, ProviderDescriptor } from "@/lib/api";
import { t } from "@/lib/i18n";
import { SHOWN_CHOICES, emptyServers, keyServices, localChoices, readyChoices, type StartOption } from "./flow";
import { KeyForm } from "./KeyForm";
import { Way } from "./parts";

/** A way to sign in with the owner's own account. Only ones that can really answer belong here. */
export interface AccountSlot {
  id: string;
  render: (use: (o: StartOption) => void) => ReactNode;
}

export interface ConnectStepProps {
  accounts: readonly AccountSlot[];
  models: readonly StartOption[];
  probes: readonly LocalProbe[];
  /** Still looking on this computer. */
  looking: boolean;
  catalog: readonly ProviderDescriptor[];
  /** The way being connected right now. */
  busy: string | null;
  keyOpen: boolean;
  moreOpen: boolean;
  keyService?: string;
  onReady: (m: StartOption) => void;
  onLocal: (p: LocalProbe) => void;
  onKey: (service: ProviderDescriptor, key: string) => void;
  /** Practice mode. Absent for an employee already in it. */
  onDemo?: () => void;
  /** Go on without an AI. Absent where an AI is the point, as when connecting one for an employee. */
  onLater?: () => void;
  onKeyOpen: (open: boolean) => void;
  onMore: () => void;
  onLookAgain: () => void;
  onFreeKey: () => void;
  onOther: () => void;
}

export function costNote(m: Pick<StartOption, "cost">): string {
  return t(`firstRun.cost.${m.cost}`);
}

export function ConnectStep(p: ConnectStepProps) {
  const waiting = p.busy !== null;
  const ways: { id: string; node: ReactNode }[] = [
    ...p.accounts.map((a) => ({ id: a.id, node: a.render(p.onReady) })),
    ...readyChoices(p.models).map((m) => ({
      id: m.account_id,
      node: <Way icon={m.cost === "local" || m.cost === "local_server" ? Cpu : Sparkles} title={t("firstRun.connect.use", { name: m.account_name })} note={`${m.display_name}. ${costNote(m)}`} disabled={waiting} onClick={() => p.onReady(m)} />,
    })),
    ...localChoices(p.probes).map((s) => ({
      id: s.provider,
      node: <Way icon={Cpu} title={t("firstRun.connect.use", { name: s.provider_name })} note={`${t("firstRun.connect.found")} ${t("firstRun.cost.local")}`} busy={p.busy === s.provider} disabled={waiting} onClick={() => p.onLocal(s)} />,
    })),
    ...(p.onDemo ? [{ id: "demo", node: <Way icon={Eye} title={t("firstRun.connect.demo")} note={t("firstRun.connect.demoNote")} busy={p.busy === "demo"} disabled={waiting} onClick={p.onDemo} /> }] : []),
    {
      id: "key",
      node: (
        <>
          <Way icon={KeyRound} title={t("firstRun.connect.key")} note={t("firstRun.connect.keyNote")} expanded={p.keyOpen} disabled={waiting} onClick={() => p.onKeyOpen(!p.keyOpen)} />
          {p.keyOpen && <KeyForm services={keyServices(p.catalog)} busy={p.busy === "key"} initialService={p.keyService} onConnect={p.onKey} onFreeKey={p.onFreeKey} onOther={p.onOther} />}
        </>
      ),
    },
  ];
  // An open key form is never hidden behind "More".
  const shown = p.moreOpen || p.keyOpen ? ways : ways.slice(0, SHOWN_CHOICES);
  const empty = emptyServers(p.probes);
  return (
    <>
      <ul className="start-ways">
        {shown.map((w) => (
          <li key={w.id}>{w.node}</li>
        ))}
        {p.onLater && (
          <li>
            <Way icon={Hourglass} title={t("firstRun.connect.later")} note={t("firstRun.connect.laterNote")} disabled={waiting} onClick={p.onLater} />
          </li>
        )}
      </ul>
      <div className="start-actions start-quiet">
        {p.looking ? (
          <span className="start-looking">
            <Spinner label={t("firstRun.connect.looking")} /> {t("firstRun.connect.looking")}
          </span>
        ) : (
          <Button variant="ghost" size="sm" icon={Search} onClick={p.onLookAgain} disabled={waiting}>
            {t("firstRun.connect.lookAgain")}
          </Button>
        )}
        {shown.length < ways.length && (
          <Button variant="ghost" size="sm" onClick={p.onMore}>
            {t("firstRun.connect.more")}
          </Button>
        )}
      </div>
      {empty.map((s) => (
        <p key={s.provider} className="start-note">
          {t("firstRun.connect.noModels", { name: s.provider_name })}
        </p>
      ))}
    </>
  );
}

/** The state hook kept apart so the step itself stays a plain picture of its props. */
export function useConnectPanels() {
  const [keyOpen, setKeyOpen] = useState(false);
  const [moreOpen, setMoreOpen] = useState(false);
  return { keyOpen, setKeyOpen, moreOpen, setMoreOpen };
}
