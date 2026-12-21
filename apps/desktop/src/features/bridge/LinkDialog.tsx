import { useEffect, useRef, useState, type FormEvent } from "react";
import { ArrowDownToLine, ArrowUpFromLine, Copy } from "lucide-react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Spinner } from "@/components/ui";
import { bridgeApi, type BridgeStatus, type JoinFailure, type PairingCode } from "@/lib/api-bridge";
import { copyText } from "@/lib/clipboard";
import { formatClock } from "@/lib/format";
import { t as translate, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { addressLabel, codeExpired, suggestedAddress } from "./logic";
import { useBridgeAction } from "./useBridge";
import { PassphraseDialog } from "./PassphraseDialog";

type Step = "choose" | "make" | "paste";

/** Linking a PC, from either side: one makes a code, the other pastes it. Mounted only while open. */
export function LinkDialog({ status, onClose }: { status: BridgeStatus; onClose: () => void }) {
  const t = useT();
  const [step, setStep] = useState<Step>("choose");
  return (
    <Dialog open onClose={onClose} title={t("bridge.linkPc")}>
      {step === "choose" && (
        <div className="bridge-ways">
          <Way icon={ArrowDownToLine} title={t("bridge.link.use")} note={t("bridge.link.useNote")} onClick={() => setStep("make")} />
          <Way icon={ArrowUpFromLine} title={t("bridge.link.share")} note={status.main ? t("bridge.fail.already_linked") : t("bridge.link.shareNote")} disabled={status.main !== null} onClick={() => setStep("paste")} />
        </div>
      )}
      {step === "make" && <MakeCode status={status} onDone={onClose} />}
      {step === "paste" && <PasteCode onDone={onClose} />}
    </Dialog>
  );
}

function Way({ icon: Icon, title, note, disabled, onClick }: { icon: typeof Copy; title: string; note: string; disabled?: boolean; onClick: () => void }) {
  return (
    <button type="button" className="bridge-way" disabled={disabled} onClick={onClick}>
      <Icon size={20} aria-hidden />
      <span>
        <strong>{title}</strong>
        <small>{note}</small>
      </span>
    </button>
  );
}

function MakeCode({ status, onDone }: { status: BridgeStatus; onDone: () => void }) {
  const t = useT();
  const action = useBridgeAction();
  const [ip, setIp] = useState(() => suggestedAddress(status));
  const [code, setCode] = useState<PairingCode | null>(null);
  const [now, setNow] = useState(() => new Date());
  const [before] = useState(() => new Set(status.computers.filter((c) => c.waiting).map((c) => c.id)));
  const paired = code !== null && status.computers.some((c) => c.waiting && !before.has(c.id));
  const done = paired || status.stopped;

  useEffect(() => {
    if (done) onDone();
  }, [done, onDone]);
  useEffect(() => {
    if (!code) return;
    const timer = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(timer);
  }, [code]);
  // Closing the dialog withdraws the code. One that was used is gone already.
  const shown = useRef(false);
  shown.current = code !== null;
  useEffect(
    () => () => {
      if (shown.current) bridgeApi.cancelCode().catch((e: Error) => toast("error", translate("bridge.link.notWithdrawn"), e.message));
    },
    [],
  );

  const make = () =>
    action.run(async () => {
      if (status.listening?.split(":")[0] !== ip) await bridgeApi.accept(ip);
      setCode(await bridgeApi.newCode());
      setNow(new Date());
    });

  if (status.addresses.length === 0) return <p>{t("bridge.link.noNetwork")}</p>;
  const expired = code !== null && codeExpired(code.expires_at, now);
  return (
    <div className="bridge-form">
      {code && !expired ? (
        <>
          <p>{t("bridge.link.whereToPaste")}</p>
          <output className="bridge-code selectable" aria-label={t("bridge.link.codeLabel")}>
            {code.code}
          </output>
          <div className="toolbar">
            <Button variant="primary" icon={Copy} onClick={() => void copyText(code.code, t("bridge.link.copied"))}>
              {t("bridge.link.copy")}
            </Button>
            <Spinner label={t("bridge.link.waiting")} />
          </div>
          <p className="field-hint">{t("bridge.link.once", { time: formatClock(code.expires_at) })}</p>
        </>
      ) : (
        <>
          {expired && <p role="status">{t("bridge.link.expired")}</p>}
          {status.addresses.length > 1 && (
            <Field label={t("bridge.link.address")} hint={t("bridge.link.addressHint")}>
              {(p) => (
                <select className="select" value={ip} onChange={(e) => setIp(e.target.value)} {...p}>
                  {status.addresses.map((a) => (
                    <option key={a.ip} value={a.ip}>
                      {addressLabel(a)}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          )}
          <p>{t("bridge.link.windowsAsks")}</p>
          <div className="toolbar">
            <Button variant="primary" onClick={make} busy={action.busy}>
              {t("bridge.link.make")}
            </Button>
          </div>
        </>
      )}
      {action.error && <ErrorState compact error={action.error} title={t("bridge.link.noCode")} />}
      <PassphraseDialog action={action} />
    </div>
  );
}

function PasteCode({ onDone }: { onDone: () => void }) {
  const t = useT();
  const action = useBridgeAction();
  const [code, setCode] = useState("");
  const [failed, setFailed] = useState<JoinFailure | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!code.trim()) return;
    setFailed(null);
    action.run(async () => {
      const result = await bridgeApi.join(code);
      if (result.outcome === "linked") onDone();
      else setFailed(result.why);
    });
  };
  return (
    <form className="bridge-form" onSubmit={submit}>
      <Field label={t("bridge.link.paste")} hint={t("bridge.link.pasteHint")} error={failed && t(`bridge.fail.${failed}`)}>
        {(p) => <textarea className="input bridge-paste" rows={3} spellCheck={false} autoComplete="off" value={code} onChange={(e) => setCode(e.target.value)} data-autofocus {...p} />}
      </Field>
      <div className="toolbar">
        <Button type="submit" variant="primary" busy={action.busy} disabled={!code.trim()}>
          {t("bridge.link.join")}
        </Button>
      </div>
      {action.error && <ErrorState compact error={action.error} title={t("bridge.link.notLinked")} />}
      <PassphraseDialog action={action} />
    </form>
  );
}
