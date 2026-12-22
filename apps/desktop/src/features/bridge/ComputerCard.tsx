import { Monitor } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { Disclosure } from "@/components/Disclosure";
import { Button, Field, Status, Switch } from "@/components/ui";
import { bridgeApi, type BridgeStatus, type PairedComputer } from "@/lib/api-bridge";
import { formatBytes, formatRelative } from "@/lib/format";
import { formatList, formatNumber, useT } from "@/lib/i18n";
import type { BridgeAction } from "./useBridge";
import { WorkDialog } from "./WorkDialog";
import { WorkTerms } from "./WorkTerms";

/** One linked PC. `isMain`: it uses the models of this one; otherwise this one uses its. */
export function ComputerCard({ computer: c, isMain, status, action }: { computer: PairedComputer; isMain: boolean; status: BridgeStatus; action: BridgeAction }) {
  const t = useT();
  const [removing, setRemoving] = useState(false);
  const names = { name: c.name, here: status.this_computer };
  const remove = () => action.run(async () => {
    await bridgeApi.remove(c.id);
    setRemoving(false);
  });

  return (
    <section className="bridge-pc" aria-label={c.name}>
      <header className="bridge-pc-head">
        <Monitor size={18} aria-hidden />
        <h2>{c.name}</h2>
        <Status tone={c.connected ? "ok" : "neutral"}>{t(c.connected ? "bridge.connected" : "bridge.away")}</Status>
      </header>
      {c.waiting ? (
        <div className="bridge-compare">
          <h3>{t("bridge.compare.title")}</h3>
          {c.check_number && <output className="bridge-number num">{c.check_number}</output>}
          <p>{t("bridge.compare.body", names)}</p>
          <div className="toolbar">
            <Button variant="primary" busy={action.busy} disabled={!c.check_number || status.stopped} onClick={() => action.run(() => bridgeApi.confirm(c.id))}>
              {t("bridge.compare.same")}
            </Button>
            <Button variant="danger-quiet" disabled={action.busy} onClick={remove}>
              {t("bridge.compare.different")}
            </Button>
          </div>
        </div>
      ) : (
        <>
          <Switch checked={c.models_allowed} disabled={action.busy} label={t(isMain ? "bridge.share" : "bridge.use", names)} onChange={(on) => action.run(() => bridgeApi.setPermission(c.id, "models", on))} />
          <p className="bridge-pc-note">{isMain ? <Shared c={c} own={status.own_models} /> : <Offered c={c} here={status.this_computer} />}</p>
          <TaskSwitch c={c} isMain={isMain} status={status} action={action} />
          <Disclosure inline title={t("bridge.details")}>
            <div className="bridge-form">
              {!c.connected && c.last_seen_at && <p>{t("bridge.lastSeen", { when: formatRelative(c.last_seen_at) })}</p>}
              <Switch checked={c.reports_allowed} disabled={action.busy} label={t(isMain ? "bridge.reportsOut" : "bridge.reportsIn", names)} onChange={(on) => action.run(() => bridgeApi.setPermission(c.id, "reports", on))} />
              {c.connected && c.cpu_percent !== null && c.memory_total_bytes !== null && (
                <p className="num">{t("bridge.load", { cpu: formatNumber(c.cpu_percent / 100, { style: "percent", maximumFractionDigits: 0 }), free: formatBytes(c.memory_available_bytes), total: formatBytes(c.memory_total_bytes) })}</p>
              )}
              {isMain && <MainAddress key={c.address} c={c} action={action} disabled={status.stopped} />}
              <div className="toolbar">
                <Button variant="danger-quiet" onClick={() => setRemoving(true)}>
                  {t("bridge.unlink")}
                </Button>
              </div>
            </div>
          </Disclosure>
        </>
      )}
      <ConfirmDialog open={removing} onClose={() => setRemoving(false)} onConfirm={remove} title={t("bridge.unlinkTitle", names)} confirmLabel={t("bridge.unlink")} danger busy={action.busy}>
        <p>{t("bridge.unlinkBody")}</p>
      </ConfirmDialog>
    </section>
  );
}

/** Tasks: given to the other PC, or done here for the main one on terms the owner chose. */
function TaskSwitch({ c, isMain, status, action }: { c: PairedComputer; isMain: boolean; status: BridgeStatus; action: BridgeAction }) {
  const t = useT();
  const [editing, setEditing] = useState(false);
  const set = (on: boolean) => (on && isMain ? setEditing(true) : action.run(() => bridgeApi.setPermission(c.id, "tasks", on)));
  return (
    <>
      <Switch checked={c.tasks_allowed} disabled={action.busy || (status.stopped && !c.tasks_allowed)} label={t(isMain ? "bridge.work.take" : "bridge.work.give", { name: c.name })} onChange={set} />
      {!isMain && <p className="bridge-pc-note">{t(c.tasks_allowed ? "bridge.work.giveHow" : "bridge.work.giveNote", { name: c.name })}</p>}
      {isMain && !c.tasks_allowed && <p className="bridge-pc-note">{t("bridge.work.takeNote")}</p>}
      {isMain && c.tasks_allowed && status.work && <WorkTerms c={c} work={status.work} action={action} stopped={status.stopped} onEdit={() => setEditing(true)} />}
      {editing && <WorkDialog c={c} before={status.work} action={action} onClose={() => setEditing(false)} />}
    </>
  );
}

function Offered({ c, here }: { c: PairedComputer; here: string }) {
  const t = useT();
  if (!c.models_allowed) return t("bridge.useNote");
  if (!c.connected) return t("bridge.awayNote", { name: c.name });
  if (c.models.length === 0) return t("bridge.noneOffered", { name: c.name, here });
  return t("bridge.offered", { list: formatList(c.models) });
}

function Shared({ c, own }: { c: PairedComputer; own: string[] }) {
  const t = useT();
  if (own.length === 0) {
    return (
      <>
        {t("bridge.noOwnModels")} <Link to="/local">{t("bridge.setUpLocal")}</Link>
      </>
    );
  }
  return t(c.models_allowed ? "bridge.shared" : "bridge.shareNote", { list: formatList(own) });
}

function MainAddress({ c, action, disabled }: { c: PairedComputer; action: BridgeAction; disabled: boolean }) {
  const t = useT();
  const [address, setAddress] = useState(c.address ?? "");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    action.run(() => bridgeApi.setMainAddress(address.trim()));
  };
  return (
    <form onSubmit={submit}>
      <Field label={t("bridge.address", { name: c.name })} hint={t("bridge.addressHint")}>
        {(p) => (
          <div className="toolbar">
            <input className="input" value={address} spellCheck={false} onChange={(e) => setAddress(e.target.value)} {...p} />
            <Button type="submit" busy={action.busy} disabled={disabled || address.trim() === "" || address.trim() === c.address}>
              {t("common.save")}
            </Button>
          </div>
        )}
      </Field>
    </form>
  );
}
