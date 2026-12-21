/**
 * "While you were away" on Home: a short card of what happened since the
 * signed-in person last looked. Built from the briefing, finished tasks, open
 * questions and recorded usage; nothing is estimated and no model is asked.
 * Shows nothing when nothing happened.
 */
import { AlertTriangle, CheckCircle2, CircleDollarSign, Inbox, MessageCircleQuestion, type LucideIcon } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { List, ListRow } from "@/components/ListRow";
import { Button, Panel } from "@/components/ui";
import { AppError, hasBackend, type IsoDateTime } from "@/lib/api";
import { awayApi } from "@/lib/api-away";
import { AWAY_MIN_MS, awayRecap, nextRecapSince, type RecapKind, type RecapUsage } from "@/lib/awayRecap";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useBriefing, useSessionState, useTasksDoneSince, useUsageSummary } from "@/lib/queries";
import { useOpenQuestions } from "@/features/questions/QuestionCards";

const ICON: Record<RecapKind, LucideIcon> = {
  waiting: Inbox,
  questions: MessageCircleQuestion,
  errors: AlertTriangle,
  finished: CheckCircle2,
  spent: CircleDollarSign,
};

const TONE: Record<RecapKind, "ok" | "warn" | "danger" | "accent" | undefined> = {
  waiting: "accent",
  questions: "accent",
  errors: "danger",
  finished: undefined,
  spent: undefined,
};

// Kept for the whole window session, so the card survives a visit to the
// page a line links to, until the owner dismisses it.
let shownSince: IsoDateTime | null = null;
let lastMark = 0;
let marking: Promise<void> | null = null;

/** Record a look unless one was recorded a moment ago; a long absence opens a recap. */
function markLooked(force = false): Promise<void> {
  if (!hasBackend()) return Promise.resolve();
  if (marking) return marking;
  if (!force && Date.now() - lastMark < 60_000) return Promise.resolve();
  marking = awayApi
    .markLooked()
    .then((previous) => {
      lastMark = Date.now();
      shownSince = nextRecapSince(shownSince, previous);
    })
    .catch((e: unknown) => console.warn("home_mark_looked failed", e))
    .finally(() => {
      marking = null;
    });
  return marking;
}

/** Since when the recap covers, or null when there is nothing to recap. */
function useAwaySince(): [IsoDateTime | null, () => void] {
  const [since, setSince] = useState<IsoDateTime | null>(shownSince);
  useEffect(() => {
    let live = true;
    const look = (force: boolean) =>
      void markLooked(force).then(() => {
        if (live) setSince(shownSince);
      });
    look(false);
    // Home left open while the owner was away: coming back to the window counts as a new look.
    const onVisible = () => {
      if (document.visibilityState === "visible" && Date.now() - lastMark >= AWAY_MIN_MS) look(true);
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      live = false;
      document.removeEventListener("visibilitychange", onVisible);
      // Leaving Home counts as having looked, so a quick return shows no recap.
      void markLooked(true);
    };
  }, []);
  const dismiss = useCallback(() => {
    shownSince = null;
    setSince(null);
  }, []);
  return [since, dismiss];
}

export function AwayRecap() {
  const [since, dismiss] = useAwaySince();
  if (!since) return null;
  return <AwayRecapCard since={since} onDismiss={dismiss} />;
}

export function AwayRecapCard({ since, onDismiss }: { since: IsoDateTime; onDismiss: () => void }) {
  const briefing = useBriefing();
  const finished = useTasksDoneSince(since);
  const questions = useOpenQuestions();
  const session = useSessionState();
  // Usage is owner data: only owners and admins may read it, so nobody else asks (a refusal is audited).
  const role = session.data?.user?.role;
  const readsUsage = role === "owner" || role === "admin";
  const usage = useUsageSummary(since, null, readsUsage);
  // Wait for every part, so the card does not grow line by line. A part that
  // failed leaves its line out; spending says so (see `awayRecap`).
  if (!briefing.data || !session.data || finished.isPending || questions.isPending || (readsUsage && usage.isPending)) return null;
  const usageState: RecapUsage = !readsUsage ? "hidden" : (usage.data ?? (usage.error instanceof AppError && usage.error.code === "permission_denied" ? "hidden" : "failed"));
  const lines = awayRecap({ since, briefing: briefing.data, finished: finished.data ?? [], questions: questions.data ?? [], usage: usageState });
  if (lines.length === 0) return null;
  return (
    <Panel
      title={t("awayRecap.title")}
      className="away-recap"
      flush
      actions={
        <Button size="sm" variant="ghost" onClick={onDismiss}>
          {t("awayRecap.gotIt")}
        </Button>
      }
    >
      <p className="away-recap-since">{t("awayRecap.lastLooked", { when: formatRelative(since) })}</p>
      <List label={t("awayRecap.title")}>
        {lines.map((l) => {
          const Icon = ICON[l.kind];
          return <ListRow key={l.kind + l.text} to={l.to} tone={TONE[l.kind]} leading={<Icon size={16} aria-hidden />} title={l.text} meta={l.detail ?? undefined} />;
        })}
      </List>
    </Panel>
  );
}

/** For tests: forget the session's recap state. */
export function resetAwayRecapForTests() {
  shownSince = null;
  lastMark = 0;
  marking = null;
}
