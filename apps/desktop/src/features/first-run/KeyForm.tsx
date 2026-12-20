/**
 * "I have an API key": which service, the key, one button. The key is read
 * from its field once, at submit, and never put in React state or storage.
 */
import { useRef, useState, type FormEvent } from "react";
import { Button, Field } from "@/components/ui";
import type { ProviderDescriptor } from "@/lib/api";
import { listingTestBilling, testBillingText } from "@/lib/api-connection";
import { t } from "@/lib/i18n";
import { serviceOfKey } from "./flow";

export interface KeyFormProps {
  services: readonly ProviderDescriptor[];
  busy: boolean;
  /** Already chosen, when trying another key. */
  initialService?: string;
  onConnect: (service: ProviderDescriptor, key: string) => void;
  onFreeKey: () => void;
  /** Services that need more than a key. */
  onOther: () => void;
}

export function KeyForm({ services, busy, initialService = "", onConnect, onFreeKey, onOther }: KeyFormProps) {
  const [kind, setKind] = useState(initialService);
  const [missing, setMissing] = useState(false);
  const keyRef = useRef<HTMLInputElement>(null);
  const service = services.find((s) => s.kind === kind);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const key = keyRef.current?.value.trim() ?? "";
    setMissing(true);
    if (!service || !key) return;
    if (keyRef.current) keyRef.current.value = "";
    setMissing(false);
    onConnect(service, key);
  };

  return (
    <form className="start-key" onSubmit={submit} noValidate>
      <Field label={t("firstRun.key.label")} hint={t("firstRun.key.hint")} error={missing ? t("firstRun.key.missing") : null}>
        {(p) => (
          <input
            ref={keyRef}
            className="input mono"
            type="password"
            autoComplete="off"
            spellCheck={false}
            autoFocus
            onChange={(e) => {
              setMissing(false);
              const found = serviceOfKey(e.target.value);
              if (found && services.some((s) => s.kind === found)) setKind(found);
            }}
            {...p}
          />
        )}
      </Field>
      <Field label={t("firstRun.key.service")}>
        {(p) => (
          <select className="select" value={kind} onChange={(e) => setKind(e.target.value)} {...p}>
            <option value="">{t("firstRun.key.choose")}</option>
            {services.map((s) => (
              <option key={s.kind} value={s.kind}>
                {s.name}
              </option>
            ))}
          </select>
        )}
      </Field>
      <p className="start-note">
        {t("firstRun.key.cost")} {service && testBillingText(listingTestBilling(service))}
      </p>
      <div className="start-actions">
        <Button type="submit" variant="primary" busy={busy}>
          {t("firstRun.key.connect")}
        </Button>
        <Button variant="ghost" onClick={onFreeKey}>
          {t("firstRun.key.free")}
        </Button>
        <Button variant="ghost" onClick={onOther}>
          {t("firstRun.key.other")}
        </Button>
      </div>
    </form>
  );
}
