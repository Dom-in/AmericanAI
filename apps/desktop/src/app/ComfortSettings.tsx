/**
 * Settings > Appearance rows for the per-computer comfort options (appearance.ts): contrast,
 * text size, density and the send key. Rendered inside the Appearance panel's definition list.
 */
import { Segmented, Switch } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { TEXT_SCALES, setComfort, useComfort, type Density, type SendKey, type TextScale } from "./appearance";

export function ComfortSettings() {
  const t = useT();
  const comfort = useComfort();
  return (
    <>
      <dt>{t("app.contrast")}</dt>
      <dd>
        <Switch checked={comfort.contrast === "more"} onChange={(on) => setComfort({ contrast: on ? "more" : "system" })} label={t("app.moreContrast")} />
        <p className="field-hint">{t("app.moreContrastHint")}</p>
      </dd>
      <dt>{t("app.textSize")}</dt>
      <dd>
        <Segmented label={t("app.textSize")} value={String(comfort.textScale)} options={TEXT_SCALES.map((s) => ({ value: String(s), label: t(`app.textScale.${s}`) }))} onChange={(v) => setComfort({ textScale: Number(v) as TextScale })} />
        <p className="field-hint">{t("app.textSizeHint")}</p>
      </dd>
      <dt>{t("app.density")}</dt>
      <dd>
        <Segmented<Density>
          label={t("app.density")}
          value={comfort.density}
          options={[
            { value: "comfortable", label: t("app.densityComfortable") },
            { value: "compact", label: t("app.densityCompact") },
          ]}
          onChange={(density) => setComfort({ density })}
        />
        <p className="field-hint">{t("app.densityHint")}</p>
      </dd>
      <dt>{t("app.sendWith")}</dt>
      <dd>
        <Segmented<SendKey>
          label={t("app.sendWith")}
          value={comfort.sendKey}
          options={[
            { value: "enter", label: "Enter" },
            { value: "ctrl-enter", label: "Ctrl+Enter" },
          ]}
          onChange={(sendKey) => setComfort({ sendKey })}
        />
        <p className="field-hint">{comfort.sendKey === "enter" ? t("app.sendEnterHint") : t("app.sendCtrlEnterHint")}</p>
      </dd>
    </>
  );
}
