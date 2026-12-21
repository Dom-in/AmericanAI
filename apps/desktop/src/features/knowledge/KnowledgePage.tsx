import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { BookOpen, FileText, Plus, Search, StickyNote } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useSearchParams } from "react-router";
import { Disclosure } from "@/components/Disclosure";
import { List, ListRow } from "@/components/ListRow";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, EmptyState, Page, Skeleton } from "@/components/ui";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { knowledgeApi, type DocumentId, type DocumentInfo, type KnowledgeDocument } from "@/lib/api-knowledge";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { audienceLabel, excerpt, type Names } from "@/lib/knowledge";
import { useOrgView } from "@/lib/queries";
import { markedParts } from "@/lib/knowledge-sources";
import { DocumentDialog } from "./DocumentDialog";
import { DocumentEditor } from "./DocumentEditor";
import "./knowledge.css";

const SEARCH_DEBOUNCE_MS = 250;

/** What is written down for a company's employees, and who may read it. */
export function KnowledgePage() {
  return (
    <Page wide title={t("knowledge.title")} description={t("knowledge.description")} actions={<CompanyPicker />}>
      <CompanyGate>{(companyId) => <Knowledge key={companyId} companyId={companyId} />}</CompanyGate>
    </Page>
  );
}

function Knowledge({ companyId }: { companyId: string }) {
  const [text, setText] = useState("");
  const [query, setQuery] = useState("");
  // A source under an answer links to its document, so which one is open is in the address.
  const [params, setParams] = useSearchParams();
  const open: DocumentId | null = params.get("document");
  const marked = useMemo(() => markedParts(params.get("parts")), [params]);
  const setOpen = (id: DocumentId | null) => setParams(id ? { document: id } : {}, { replace: true });
  const [editing, setEditing] = useState<KnowledgeDocument | "new" | null>(null);

  useEffect(() => {
    const timer = window.setTimeout(() => setQuery(text.trim()), SEARCH_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [text]);

  const overview = useQuery({ queryKey: queryKeys.knowledge(companyId), queryFn: () => knowledgeApi.overview(companyId) });
  const found = useQuery({
    queryKey: queryKeys.knowledgeSearch(companyId, query),
    queryFn: () => knowledgeApi.search(companyId, query),
    enabled: query !== "",
    placeholderData: keepPreviousData,
  });
  const org = useOrgView(companyId, true);
  const names = useMemo<Names | undefined>(
    () =>
      org.data && {
        departments: org.data.departments,
        employees: org.data.employees.map(({ employee: e }) => ({ id: e.id, name: e.name, works: e.status !== "retired" })),
      },
    [org.data],
  );

  if (overview.error) return <LoadProblem error={overview.error} title={t("knowledge.loadFailed")} onRetry={() => void overview.refetch()} />;
  if (overview.isPending)
    return (
      <div className="panel">
        <Skeleton lines={5} />
      </div>
    );
  const { documents, can_edit: canEdit } = overview.data;
  const add = canEdit && (
    <Button variant="primary" icon={Plus} onClick={() => setEditing("new")}>
      {t("knowledge.add")}
    </Button>
  );
  const info = (id: DocumentId) => documents.find((d) => d.id === id);

  return (
    <>
      <section className="panel">
        {documents.length > 0 && (
          <header className="panel-head">
            <div className="toolbar">
              <label className="search">
                <Search size={14} aria-hidden />
                <span className="sr-only">{t("knowledge.search")}</span>
                <input className="input" placeholder={t("knowledge.search")} value={text} onChange={(e) => setText(e.target.value)} />
              </label>
            </div>
            {add && <div className="panel-actions">{add}</div>}
          </header>
        )}
        <div className="panel-body panel-body-flush">
          {documents.length === 0 ? (
            <EmptyState icon={BookOpen} title={t("knowledge.empty")} actions={add}>
              <p>{canEdit ? t("knowledge.emptyBody") : t("knowledge.emptyReadOnly")}</p>
            </EmptyState>
          ) : query === "" ? (
            <List label={t("knowledge.title")}>
              {documents.map((d) => (
                <DocumentRow key={d.id} doc={d} names={names} onOpen={() => setOpen(d.id)} />
              ))}
            </List>
          ) : found.error ? (
            <LoadProblem error={found.error} title={t("knowledge.searchFailed")} onRetry={() => void found.refetch()} />
          ) : found.isPending ? (
            <Skeleton lines={3} />
          ) : found.data.length === 0 ? (
            <EmptyState
              compact
              icon={Search}
              title={t("knowledge.noMatch")}
              actions={
                <Button size="sm" onClick={() => setText("")}>
                  {t("knowledge.showAll")}
                </Button>
              }
            />
          ) : (
            <List label={t("knowledge.results")}>
              {found.data.map((h) => (
                <DocumentRow key={h.document} doc={info(h.document)} title={h.title} passage={excerpt(h.text, query)} names={names} onOpen={() => setOpen(h.document)} />
              ))}
            </List>
          )}
        </div>
      </section>

      <Disclosure title={t("knowledge.how.title")} summary={t("knowledge.how.summary")}>
        <ul className="knowledge-how">
          <li>{t("knowledge.how.search")}</li>
          <li>{t("knowledge.how.apps")}</li>
          <li>{t("knowledge.how.leaves")}</li>
          <li>{t("knowledge.how.repeat")}</li>
        </ul>
      </Disclosure>

      {open && (
        <DocumentDialog
          companyId={companyId}
          id={open}
          names={names}
          canEdit={canEdit}
          marked={marked}
          onClose={() => setOpen(null)}
          onEdit={(doc) => {
            setOpen(null);
            setEditing(doc);
          }}
        />
      )}
      {editing && <DocumentEditor companyId={companyId} doc={editing === "new" ? null : editing} names={names} limits={overview.data} onClose={() => setEditing(null)} />}
    </>
  );
}

/** One document; in search results with the passage that matched instead of who changed it. */
function DocumentRow({ doc, title, passage, names, onOpen }: { doc: DocumentInfo | undefined; title?: string; passage?: string; names: Names | undefined; onOpen: () => void }) {
  const readers = doc && audienceLabel(doc.audience, names);
  const Icon = doc?.file_name ? FileText : StickyNote;
  return (
    <ListRow
      className={passage ? "knowledge-hit" : undefined}
      leading={<Icon size={16} aria-hidden />}
      title={doc?.title ?? title}
      meta={passage ?? readers?.text}
      trailing={
        <>
          {readers?.nobody && <Badge tone="warn">{t("knowledge.readers.nobodyBadge")}</Badge>}
          {doc && (
            <span className="muted" title={formatDateTime(doc.updated_at)}>
              {formatRelative(doc.updated_at)}
            </span>
          )}
        </>
      }
      onSelect={onOpen}
    />
  );
}
