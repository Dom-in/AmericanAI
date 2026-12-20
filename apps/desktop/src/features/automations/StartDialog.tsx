import { ChevronRight, type LucideIcon } from "lucide-react";
import { Dialog } from "@/components/Dialog";
import { t } from "@/lib/i18n";
import "../records/records.css";

/** One way to make an automation: what starts it, in plain words, and the form it opens. */
export interface StartWay {
  key: string;
  icon: LucideIcon;
  title: string;
  hint: string;
  open: () => void;
}

/** One question instead of a button per form: how should the new automation start? */
export function StartDialog({ open, ways, onClose }: { open: boolean; ways: StartWay[]; onClose: () => void }) {
  return (
    <Dialog open={open} onClose={onClose} title={t("records.auto.start.title")}>
      <StartWays
        ways={ways}
        onPick={(way) => {
          onClose();
          way.open();
        }}
      />
    </Dialog>
  );
}

export function StartWays({ ways, onPick }: { ways: StartWay[]; onPick: (way: StartWay) => void }) {
  return (
    <ul className="rec-list">
      {ways.map((way) => (
        <li key={way.key}>
          <button type="button" className="rec-row rec-pick is-expandable" onClick={() => onPick(way)}>
            <span className="rec-mark" aria-hidden>
              <way.icon size={16} />
            </span>
            <span className="rec-text">
              <strong>{way.title}</strong>
              <span className="rec-meta">{way.hint}</span>
            </span>
            <ChevronRight size={16} aria-hidden />
          </button>
        </li>
      ))}
    </ul>
  );
}
