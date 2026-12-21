import { formatNumber } from "@/lib/i18n";

const SPEEDS = [75, 100, 125, 150, 175, 200];

/** How fast the voice speaks, in percent of its own speed. */
export function SpeedSelect({ value, onChange, label, id }: { value: number; onChange: (speed: number) => void; label?: string; id?: string }) {
  const speeds = SPEEDS.includes(value) ? SPEEDS : [...SPEEDS, value].sort((a, b) => a - b);
  return (
    <select className="select voice-speed" id={id} aria-label={label} title={label} value={value} onChange={(e) => onChange(Number(e.target.value))}>
      {speeds.map((s) => (
        <option key={s} value={s}>
          {formatNumber(s / 100)}×
        </option>
      ))}
    </select>
  );
}
