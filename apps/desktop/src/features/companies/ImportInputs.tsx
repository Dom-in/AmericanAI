/**
 * The values a setup file left out (aai-bundle placeholders): folders, secret
 * names, addresses and ids that belong to the machine it came from. Each is
 * saved to the backend's preview on its own; the values never come back.
 *
 * Descriptions come from the file and are untrusted: plain React text only.
 */
import { useState } from "react";
import { Badge, Button, Field, Status } from "@/components/ui";
import type { InputRequest } from "@/lib/api-bundle";
import { t } from "@/lib/i18n";
import "./import.css";

interface Props {
  inputs: readonly InputRequest[];
  /** Labels of the plan's items by key, to say what uses each value. */
  labels: ReadonlyMap<string, string>;
  /** Absent while another change is saving. */
  onSave?: (key: string, value: string) => void;
}

export function ImportInputs({ inputs, labels, onSave }: Props) {
  if (inputs.length === 0) return null;
  return (
    <section className="import-section" aria-labelledby="import-inputs">
      <h3 id="import-inputs" className="import-heading">
        {t("bundleImport.inputs")}
      </h3>
      <p className="muted">{t("bundleImport.inputsBody")}</p>
      {inputs.map((input) => (
        <InputRow key={input.placeholder.key} input={input} usedBy={labels.get(input.used_by) ?? input.used_by} onSave={onSave} />
      ))}
    </section>
  );
}

function InputRow({ input, usedBy, onSave }: { input: InputRequest; usedBy: string; onSave?: (key: string, value: string) => void }) {
  const [value, setValue] = useState("");
  const p = input.placeholder;
  const secretLike = p.kind === "sensitive_value";
  return (
    <div className="import-input">
      <div className="import-input-head">
        <Badge>{t(`bundleImport.inputKind.${p.kind}`)}</Badge>
        <span className="faint">{t("bundleImport.inputUsedBy", { name: usedBy })}</span>
        {input.filled ? (
          <Status tone="ok">{t("bundleImport.inputFilled")}</Status>
        ) : p.required ? (
          <Status tone="warn">{t("bundleImport.inputRequired")}</Status>
        ) : (
          <span className="faint">{t("bundleImport.inputOptional")}</span>
        )}
      </div>
      <Field label={p.description || p.key} hint={t(`bundleImport.inputHint.${p.kind}`)}>
        {(a) => (
          <div className="import-input-row">
            <input
              {...a}
              className="input"
              type={secretLike ? "password" : "text"}
              autoComplete="off"
              spellCheck={false}
              value={value}
              maxLength={4000}
              onChange={(e) => setValue(e.target.value)}
            />
            <Button
              size="sm"
              disabled={!onSave || (p.required && !value.trim())}
              aria-label={t("bundleImport.inputSaveName", { name: p.description || p.key })}
              onClick={() => {
                onSave?.(p.key, value.trim());
                setValue("");
              }}
            >
              {t("bundleImport.inputSave")}
            </Button>
          </div>
        )}
      </Field>
    </div>
  );
}
