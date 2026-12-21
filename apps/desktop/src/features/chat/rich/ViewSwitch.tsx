import { useT } from "@/lib/i18n";

export type CardView = "preview" | "code";

/** Preview or Code, on a card that has both. */
export function ViewSwitch({ view, onChange, label }: { view: CardView; onChange: (view: CardView) => void; label: string }) {
  const t = useT();
  return (
    <span className="rr-switch" role="group" aria-label={label}>
      {(["preview", "code"] as const).map((v) => (
        <button key={v} type="button" className="rr-card-btn" aria-pressed={view === v} onClick={() => onChange(v)}>
          {t(v === "preview" ? "rich.preview" : "rich.code")}
        </button>
      ))}
    </span>
  );
}
