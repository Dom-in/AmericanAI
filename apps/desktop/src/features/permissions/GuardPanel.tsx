import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ShieldAlert, X } from "lucide-react";
import { useState } from "react";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, EmptyState, IconButton, Panel, Skeleton, Status, type Tone } from "@/components/ui";
import { guardApi as defaultApi, patternProblem, type GuardApi, type GuardHold } from "@/lib/api-guard";
import { formatRelative } from "@/lib/format";
import { t, tr } from "@/lib/i18n";
import { toast } from "@/lib/toast";

export const GUARD_KEY = ["destructive-guard"] as const;

const HOLD_TONE: Record<NonNullable<GuardHold["status"]>, Tone> = {
  pending: "warn",
  approved: "ok",
  executed: "ok",
  rejected: "neutral",
};

/**
 * The destructive-command guard: always on. Shows what it covers, its recent
 * holds and the owner's extra patterns. The only change offered is adding or
 * removing extra patterns, which can only make it ask about more.
 */
export function GuardPanel({ api = defaultApi }: { api?: GuardApi }) {
  const client = useQueryClient();
  const overview = useQuery({ queryKey: GUARD_KEY, queryFn: api.overview });
  const [draft, setDraft] = useState("");
  const [touched, setTouched] = useState(false);
  const save = useMutation({
    mutationFn: (patterns: string[]) => api.setPatterns(patterns),
    onSuccess: (stored) => {
      client.setQueryData(GUARD_KEY, (old: typeof overview.data) => (old ? { ...old, extra_patterns: stored } : old));
      toast("success", t("guard.saved"));
      setDraft("");
      setTouched(false);
    },
  });

  if (overview.error) {
    return (
      <Panel title={t("guard.title")}>
        <LoadProblem compact error={overview.error} title={t("guard.loadFailed")} onRetry={() => void overview.refetch()} />
      </Panel>
    );
  }
  const data = overview.data;
  const problem = patternProblem(draft);
  const full = data ? data.extra_patterns.length >= data.max_patterns : false;
  const add = () => {
    setTouched(true);
    if (!data || problem || full) return;
    save.mutate([...data.extra_patterns, draft.trim()]);
  };

  return (
    <Panel title={t("guard.title")} actions={<Status tone="ok">{t("guard.alwaysOn")}</Status>}>
      <p>{t("guard.body")}</p>
      {!data ? (
        <Skeleton lines={4} />
      ) : (
        <div className="guard">
          <h3 className="guard-heading">{t("guard.coversTitle")}</h3>
          <ul className="plain-list guard-rules">
            {data.rules.map((r) => (
              <li key={r.kind} className="guard-row">
                <ShieldAlert size={14} aria-hidden />
                {/* Translated by kind; a kind this build does not know keeps the backend's English. */}
                <span>{tr(`guard.kind.${r.kind}`, r.description)}</span>
              </li>
            ))}
          </ul>

          <h3 className="guard-heading">{t("guard.extraTitle")}</h3>
          <p className="muted">{t("guard.extraBody")}</p>
          {data.extra_patterns.length === 0 ? (
            <p className="faint">{t("guard.noExtra")}</p>
          ) : (
            <ul className="plain-list">
              {data.extra_patterns.map((p) => (
                <li key={p} className="guard-row">
                  <span className="mono">{p}</span>
                  <IconButton
                    icon={X}
                    label={t("guard.remove", { pattern: p })}
                    disabled={save.isPending}
                    onClick={() => save.mutate(data.extra_patterns.filter((x) => x !== p))}
                  />
                </li>
              ))}
            </ul>
          )}
          <form
            className="guard-row guard-add"
            onSubmit={(e) => {
              e.preventDefault();
              add();
            }}
          >
            <input
              className="input mono"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              placeholder={t("guard.placeholder")}
              aria-label={t("guard.patternLabel")}
              aria-invalid={touched && problem !== null}
              maxLength={600}
            />
            <Button type="submit" size="sm" busy={save.isPending} why={full && t("whyOff.full")}>
              {t("guard.add")}
            </Button>
            <span className="faint">{t("guard.count", { count: data.extra_patterns.length, max: data.max_patterns })}</span>
          </form>
          {touched && problem && draft.length > 0 && <p className="field-error" role="alert">{t(`guard.problem.${problem}`)}</p>}
          {save.error && <LoadProblem compact error={save.error} title={t("guard.saveFailed")} />}

          <h3 className="guard-heading">{t("guard.limitsTitle")}</h3>
          <ul className="plain-list muted">
            <li>{t("guard.limit.scripts")}</li>
            <li>{t("guard.limit.gitconfig")}</li>
            <li>{t("guard.limit.sandbox")}</li>
          </ul>

          <h3 className="guard-heading">{t("guard.holdsTitle")}</h3>
          {data.recent_holds.length === 0 ? (
            <EmptyState icon={ShieldAlert} title={t("guard.noHolds")} compact />
          ) : (
            <ul className="plain-list">
              {data.recent_holds.map((h) => (
                <li key={`${h.approval_id}-${h.at}`} className="guard-hold">
                  <Badge tone={h.status ? HOLD_TONE[h.status] : "neutral"}>{t(`guard.status.${h.status ?? "unknown"}`)}</Badge>
                  <span>{h.note}</span>
                  <span className="faint">{formatRelative(h.at)}</span>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </Panel>
  );
}
