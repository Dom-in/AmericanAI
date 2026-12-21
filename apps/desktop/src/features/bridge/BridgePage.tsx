/** Bridge Network: another PC of the owner's, linked so that companies here can use its AI models. */
import { Link2, Waypoints } from "lucide-react";
import { useCallback, useState } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { Disclosure } from "@/components/Disclosure";
import { Button, EmptyState, ErrorState, Page, Skeleton, Switch } from "@/components/ui";
import { bridgeApi, type BridgeStatus } from "@/lib/api-bridge";
import { useT } from "@/lib/i18n";
import { ComputerCard } from "./ComputerCard";
import { LinkDialog } from "./LinkDialog";
import { PassphraseDialog } from "./PassphraseDialog";
import { isNew } from "./logic";
import { WorkRequests } from "./WorkRequests";
import { useBridgeAction, useBridgeStatus, type BridgeAction } from "./useBridge";
import "./bridge.css";

export function BridgePage() {
  const t = useT();
  const status = useBridgeStatus();
  const action = useBridgeAction();
  const [linking, setLinking] = useState(false);
  const closeLink = useCallback(() => setLinking(false), []);
  const s = status.data;
  return (
    <Page title={t("nav.area.bridge.label")} description={t("bridge.description")}>
      {status.error && <ErrorState error={status.error} title={t("bridge.notLoaded")} onRetry={() => void status.refetch()} />}
      {status.isLoading ? <Skeleton lines={3} /> : s && <BridgeView status={s} action={action} onLink={() => setLinking(true)} />}
      {s && linking && <LinkDialog status={s} onClose={closeLink} />}
      <PassphraseDialog action={action} />
    </Page>
  );
}

/** Pure, so each state can be rendered without a backend. */
export function BridgeView({ status: s, action, onLink }: { status: BridgeStatus; action: BridgeAction; onLink: () => void }) {
  const t = useT();
  const fresh = isNew(s) && s.problem === null;
  const linked = s.main !== null || s.computers.length > 0;
  const linkButton = (
    <Button variant="primary" icon={Link2} onClick={onLink} disabled={s.stopped}>
      {t("bridge.linkPc")}
    </Button>
  );
  return (
    <>
      {s.stopped && (
        <p className="bridge-notice" role="status">
          {t("bridge.stopped")}
        </p>
      )}
      {action.error && <ErrorState compact error={action.error} title={t("bridge.notChanged")} />}
      {!fresh && (
        <div className="bridge-bar">
          <div>
            <Switch checked={s.on} disabled={action.busy || (s.stopped && !s.on)} label={t("bridge.switch")} onChange={(on) => action.run(() => bridgeApi.setOn(on))} />
            <p>{!s.on ? t("bridge.offNote") : s.listening ? t("bridge.foundAt", { address: s.listening }) : t("bridge.noPort")}</p>
          </div>
          {linked && linkButton}
        </div>
      )}
      {s.problem && <Problem status={s} action={action} />}
      {s.main_problem && s.main && (
        <p className="bridge-notice" role="status">
          {t(`bridge.mainProblem.${s.main_problem}`, { name: s.main.name })}
        </p>
      )}
      {!linked && s.problem !== "key_missing" && (
        <EmptyState icon={Waypoints} title={t("bridge.empty.title")} actions={linkButton}>
          <p>{t("bridge.empty.body")}</p>
        </EmptyState>
      )}
      <WorkRequests status={s} action={action} />
      {s.computers.map((c) => (
        <ComputerCard key={c.id} computer={c} isMain={false} status={s} action={action} />
      ))}
      {s.main && <ComputerCard computer={s.main} isMain status={s} action={action} />}
      <Disclosure title={t("bridge.safe.title")} summary={`${t("bridge.safe.summary")} ${t("bridge.safe.home")}`}>
        <ul className="bridge-safe">
          <li>{t("bridge.safe.texts")}</li>
          <li>{t("bridge.safe.only")}</li>
          <li>{t("bridge.safe.windows")}</li>
          <li>{t("bridge.safe.stop")}</li>
          <li>
            {t("bridge.safe.log")} <Link to="/audit">{t("nav.area.audit.label")}</Link>
          </li>
        </ul>
      </Disclosure>
    </>
  );
}

function Problem({ status: s, action }: { status: BridgeStatus; action: BridgeAction }) {
  const t = useT();
  const [asking, setAsking] = useState(false);
  const startOver = () =>
    action.run(async () => {
      await bridgeApi.startOver();
      setAsking(false);
    });
  return (
    <div className="bridge-notice" role="alert">
      <p>{t(`bridge.problem.${s.problem}`)}</p>
      {s.problem === "address_gone" &&
        s.addresses.map((a) => (
          <Button key={a.ip} size="sm" busy={action.busy} onClick={() => action.run(() => bridgeApi.accept(a.ip))}>
            {t("bridge.problem.useAddress", { address: a.ip, adapter: a.adapter })}
          </Button>
        ))}
      {s.problem === "key_missing" && (
        <Button size="sm" onClick={() => setAsking(true)}>
          {t("bridge.problem.startOver")}
        </Button>
      )}
      <ConfirmDialog open={asking} onClose={() => setAsking(false)} onConfirm={startOver} title={t("bridge.problem.startOverTitle")} confirmLabel={t("bridge.problem.startOver")} danger busy={action.busy}>
        <p>{t("bridge.problem.startOverBody")}</p>
      </ConfirmDialog>
    </div>
  );
}
