import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import { Braces, File, FileCode2, FileImage, FileText, Files, ListChecks, Search, type LucideIcon } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { List, ListRow } from "@/components/ListRow";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Button, EmptyState, Page, Skeleton } from "@/components/ui";
import { CompanyGate, CompanyPicker } from "@/components/work";
import { fileLibraryApi, type FileType, type LibraryFile } from "@/lib/api-file-library";
import { queryKeys } from "@/lib/events";
import { FILE_TYPES, NO_FILE_FILTERS, fileQuery, filtersFromParams, folderOf, isFiltered, paramsFromFilters, workLink, type FileFilters } from "@/lib/file-library";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { useOrgView } from "@/lib/queries";
import { FilePreviewDialog } from "./FilePreviewDialog";
import "./file-library.css";

const TYPE_ICON: Record<FileType, LucideIcon> = { document: FileText, data: Braces, image: FileImage, code: FileCode2, other: File };
const SEARCH_DEBOUNCE_MS = 250;

/** Every file a company's employees made or changed, newest first, read-only. */
export function FileLibraryPage() {
  return (
    <Page wide title={t("fileLibrary.title")} description={t("fileLibrary.description")} actions={<CompanyPicker />}>
      <CompanyGate>{(companyId) => <FileLibrary key={companyId} companyId={companyId} />}</CompanyGate>
    </Page>
  );
}

function FileLibrary({ companyId }: { companyId: string }) {
  const [params, setParams] = useSearchParams();
  const filters = filtersFromParams(params);
  const setFilters = useCallback(
    (patch: Partial<FileFilters>) => setParams((now) => paramsFromFilters({ ...filtersFromParams(now), ...patch }), { replace: true }),
    [setParams],
  );
  const [text, setText] = useState(filters.search);
  const [open, setOpen] = useState<LibraryFile | null>(null);
  const org = useOrgView(companyId, true);

  useEffect(() => {
    if (text === filters.search) return;
    const timer = window.setTimeout(() => setFilters({ search: text }), SEARCH_DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [text, filters.search, setFilters]);

  // The address may still name an employee of the company shown before.
  const people = org.data?.employees;
  useEffect(() => {
    if (filters.employee && people && !people.some((r) => r.employee.id === filters.employee)) setFilters({ employee: "" });
  }, [filters.employee, people, setFilters]);

  // Under "tasks": refreshed when work on a task moves on and when files are put back.
  const pages = useInfiniteQuery({
    queryKey: [...queryKeys.tasks, "files", companyId, filters],
    queryFn: ({ pageParam }) => fileLibraryApi.list(fileQuery(companyId, filters, pageParam)),
    initialPageParam: null as number | null,
    getNextPageParam: (last) => last.next,
    placeholderData: keepPreviousData,
  });
  const files = pages.data?.pages.flatMap((p) => p.files) ?? [];
  const filtered = isFiltered(filters);
  const clear = () => {
    setText("");
    setFilters(NO_FILE_FILTERS);
  };
  const taskTitle = filters.task ? files.find((f) => f.task_id === filters.task)?.task_title : null;

  return (
    <section className="panel">
      {(files.length > 0 || filtered || text !== "") && (
        <header className="panel-head">
          <div className="toolbar">
            <label className="search">
              <Search size={14} aria-hidden />
              <span className="sr-only">{t("fileLibrary.search")}</span>
              <input className="input" placeholder={t("fileLibrary.search")} value={text} onChange={(e) => setText(e.target.value)} />
            </label>
            <select className="select" aria-label={t("fileLibrary.type")} value={filters.type} onChange={(e) => setFilters({ type: e.target.value as FileFilters["type"] })}>
              <option value="">{t("fileLibrary.anyType")}</option>
              {FILE_TYPES.map((type) => (
                <option key={type} value={type}>
                  {t(`fileLibrary.type.${type}`)}
                </option>
              ))}
            </select>
            <select className="select" aria-label={t("fileLibrary.employee")} value={filters.employee} onChange={(e) => setFilters({ employee: e.target.value })}>
              <option value="">{t("fileLibrary.anyEmployee")}</option>
              {(people ?? []).map((r) => (
                <option key={r.employee.id} value={r.employee.id}>
                  {r.employee.name}
                </option>
              ))}
            </select>
            {filters.task && <Badge tone="accent">{taskTitle ? t("fileLibrary.forTask", { task: taskTitle }) : t("fileLibrary.forOneTask")}</Badge>}
            {filtered && (
              <Button size="sm" variant="ghost" onClick={clear}>
                {t("fileLibrary.showAll")}
              </Button>
            )}
          </div>
        </header>
      )}
      <div className="panel-body panel-body-flush">
        {pages.error ? (
          <LoadProblem error={pages.error} title={t("fileLibrary.loadFailed")} onRetry={() => void pages.refetch()} />
        ) : pages.isPending ? (
          <Skeleton lines={6} />
        ) : files.length === 0 && filtered ? (
          <EmptyState
            compact
            icon={Files}
            title={t("fileLibrary.noMatch")}
            actions={
              <Button size="sm" onClick={clear}>
                {t("fileLibrary.showAll")}
              </Button>
            }
          />
        ) : files.length === 0 ? (
          <EmptyState
            icon={Files}
            title={t("fileLibrary.empty")}
            actions={
              <Link to="/tasks" className="btn btn-primary">
                <ListChecks size={14} aria-hidden />
                <span>{t("fileLibrary.goToTasks")}</span>
              </Link>
            }
          >
            <p>{t("fileLibrary.emptyBody")}</p>
          </EmptyState>
        ) : (
          <List label={t("fileLibrary.title")}>
            {files.map((f) => (
              <FileRow key={f.id} file={f} onOpen={() => setOpen(f)} />
            ))}
          </List>
        )}
      </div>
      {!pages.error && !pages.isPending && (
        <footer className="table-foot file-library-foot">
          <span className="muted">{t("fileLibrary.notListed")}</span>
          {pages.hasNextPage && (
            <Button size="sm" onClick={() => void pages.fetchNextPage()} busy={pages.isFetchingNextPage}>
              {t("fileLibrary.older")}
            </Button>
          )}
        </footer>
      )}
      {open && <FilePreviewDialog companyId={companyId} file={open} onClose={() => setOpen(null)} />}
    </section>
  );
}

function FileRow({ file, onOpen }: { file: LibraryFile; onOpen: () => void }) {
  const Icon = TYPE_ICON[file.file_type];
  const work = workLink(file);
  const missing = file.on_disk.state === "missing";
  const who = file.employee_name ?? t("fileLibrary.formerEmployee");
  return (
    <ListRow
      leading={<Icon size={16} aria-hidden />}
      title={file.name}
      meta={[who, file.task_title, folderOf(file.path)].filter(Boolean).join(" · ")}
      dim={missing}
      trailing={
        <>
          {missing ? <Badge tone="warn">{t("fileLibrary.missing")}</Badge> : !file.created && <Badge>{t("fileLibrary.changed")}</Badge>}
          <span className="muted" title={formatDateTime(file.at)}>
            {formatRelative(file.at)}
          </span>
        </>
      }
      onSelect={onOpen}
      actions={
        <Link to={work.to} className="btn btn-ghost btn-sm">
          <span>{work.isTask ? t("fileLibrary.openTask") : t("fileLibrary.openRun")}</span>
        </Link>
      }
    />
  );
}
