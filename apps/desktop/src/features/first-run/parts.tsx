/** Small pieces of the guided start: the language menu, what went wrong, and a way to connect. */
import { ChevronRight, CircleAlert, type LucideIcon } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Button, Spinner } from "@/components/ui";
import { t } from "@/lib/i18n";
import type { LocaleAdapter, Problem } from "./types";

/** The language in use (Windows' own at first), changeable from every step. */
export function LanguageMenu({ adapter }: { adapter: LocaleAdapter }) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const choose = async (code: string) => {
    setBusy(true);
    setFailed(null);
    try {
      await adapter.onLocale(code);
    } catch (e) {
      setFailed(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="start-lang">
      <select className="select" aria-label={t("firstRun.language")} value={adapter.currentLocale} disabled={busy} onChange={(e) => void choose(e.target.value)}>
        {adapter.locales.map((l) => (
          <option key={l.code} value={l.code} lang={l.code}>
            {l.nativeName}
          </option>
        ))}
      </select>
      {failed && (
        <p className="start-note" role="alert">
          {t("firstRun.languageFailed", { msg: failed })}
        </p>
      )}
    </div>
  );
}

/** What happened and one button that helps. */
export function ProblemNote({ problem, onFix }: { problem: Problem; onFix: (fix: Problem["fix"]) => void }) {
  return (
    <div className="start-problem" role="alert">
      <CircleAlert size={18} aria-hidden />
      <div>
        <strong>{problem.title}</strong>
        <p>{problem.detail}</p>
        <Button size="sm" variant="primary" onClick={() => onFix(problem.fix)}>
          {t(`firstRun.fix.${problem.fix}`)}
        </Button>
      </div>
    </div>
  );
}

export interface WayProps {
  icon: LucideIcon;
  title: string;
  /** What it costs and what it is, in one line. */
  note: ReactNode;
  busy?: boolean;
  disabled?: boolean;
  expanded?: boolean;
  onClick: () => void;
}

/** One way to connect: the whole row is the button. */
export function Way({ icon: Icon, title, note, busy, disabled, expanded, onClick }: WayProps) {
  return (
    <button type="button" className="start-way" onClick={onClick} disabled={disabled || busy} aria-expanded={expanded}>
      <span className="start-way-icon" aria-hidden>
        <Icon size={20} />
      </span>
      <span className="start-way-text">
        <strong>{title}</strong>
        <span>{note}</span>
      </span>
      {busy ? <Spinner label={t("firstRun.connecting")} /> : <ChevronRight size={18} aria-hidden className="start-way-go" />}
    </button>
  );
}
