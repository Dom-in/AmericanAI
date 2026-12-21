import { AlertTriangle, BookOpen } from "lucide-react";
import { Link } from "react-router";
import type { AnswerSources, KnowledgeSource } from "@/lib/api-knowledge";
import { setCurrentCompanyId } from "@/lib/company";
import { formatDateTime } from "@/lib/format";
import { plural, useT } from "@/lib/i18n";
import { claimedOnly, documentLink } from "@/lib/knowledge-sources";
import "./knowledge.css";

/**
 * The documents the app gave an employee for a piece of work, from its own
 * record, with links. What the answer names as its source is only the
 * employee's words: a name the app did not give is pointed out, never listed.
 */
export function SourceList({ sources, text, name, companyId }: { sources: AnswerSources; /** What the employee wrote. */ text: string; name: string; companyId: string | null }) {
  const t = useT();
  const claimed = claimedOnly(text, sources);
  if (sources.documents.length === 0 && sources.hidden === 0 && claimed.length === 0) return null;
  return (
    <div className="knowledge-sources">
      {(sources.documents.length > 0 || sources.hidden > 0) && (
        <>
          <p className="muted" title={t("knowledge.sources.explain", { name })}>
            {t("knowledge.sources.given", { name })}
          </p>
          <ul>
            {sources.documents.map((s) => (
              <li key={`${s.document}-${s.version}`}>
                <SourceLink source={s} companyId={companyId} />
              </li>
            ))}
            {sources.hidden > 0 && <li className="muted">{plural("knowledge.sources.hidden", sources.hidden)}</li>}
          </ul>
        </>
      )}
      {claimed.map((title) => (
        <p key={title} className="knowledge-claimed">
          <AlertTriangle size={13} aria-hidden /> <span>{t("knowledge.sources.claimed", { title })}</span>
        </p>
      ))}
    </div>
  );
}

function SourceLink({ source: s, companyId }: { source: KnowledgeSource; companyId: string | null }) {
  const t = useT();
  const label = (
    <>
      <BookOpen size={13} aria-hidden /> {s.title}
    </>
  );
  return (
    <>
      {s.state === "deleted" || !companyId ? (
        <span>{label}</span>
      ) : (
        <Link to={documentLink(s)} onClick={() => setCurrentCompanyId(companyId)}>
          {label}
        </Link>
      )}
      {s.same_name && s.saved_at && <span className="muted"> · {t("knowledge.sources.savedAt", { when: formatDateTime(s.saved_at) })}</span>}
      {s.state !== "unchanged" && <span className="muted"> · {t(`knowledge.sources.${s.state}`)}</span>}
    </>
  );
}
