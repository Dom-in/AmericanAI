import { useQuery } from "@tanstack/react-query";
import { Copy } from "lucide-react";
import { Link } from "react-router";
import { Dialog } from "@/components/Dialog";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, EmptyState, Skeleton } from "@/components/ui";
import { PreviewCard } from "@/features/chat/rich/PreviewCard";
import { previewKindOfFile } from "@/features/chat/rich/previewRules";
import "@/features/chat/rich/rich.css";
import { fileLibraryApi, type FilePreview, type LibraryFile } from "@/lib/api-file-library";
import { copyText } from "@/lib/clipboard";
import { queryKeys } from "@/lib/events";
import { workLink } from "@/lib/file-library";
import { formatBytes, formatDateTime } from "@/lib/format";
import { t } from "@/lib/i18n";

/**
 * One file as it is on disk now, read-only. Text is shown as plain text: the
 * content is an employee's, so it is never rendered as markup in the app's page
 * or opened in another program from here. A web page or an SVG picture gets the
 * same locked preview as in chat.
 */
export function FilePreviewDialog({ companyId, file, onClose }: { companyId: string; file: LibraryFile; onClose: () => void }) {
  const preview = useQuery({ queryKey: [...queryKeys.tasks, "file-preview", companyId, file.id], queryFn: () => fileLibraryApi.preview(companyId, file.id), gcTime: 0 });
  const work = workLink(file);
  const disk = file.on_disk;
  const who = file.employee_name ?? t("fileLibrary.formerEmployee");
  return (
    <Dialog
      open
      size="lg"
      onClose={onClose}
      title={file.name}
      description={t(file.created ? "fileLibrary.madeBy" : "fileLibrary.changedBy", { name: who, when: formatDateTime(file.at) })}
      footer={
        <>
          {disk.state === "present" && (
            <Button variant="ghost" icon={Copy} onClick={() => void copyText(disk.full_path, t("fileLibrary.pathCopied"))}>
              {t("fileLibrary.copyPath")}
            </Button>
          )}
          <Link to={work.to} className="btn btn-primary" data-autofocus>
            <span>{work.isTask ? t("fileLibrary.openTask") : t("fileLibrary.openRun")}</span>
          </Link>
        </>
      }
    >
      <p className="muted mono selectable file-library-path">{file.path}</p>
      {preview.error ? (
        <LoadProblem compact error={preview.error} title={t("fileLibrary.previewFailed")} onRetry={() => void preview.refetch()} />
      ) : preview.isPending ? (
        <Skeleton lines={6} />
      ) : (
        <PreviewBody preview={preview.data} name={file.name} />
      )}
    </Dialog>
  );
}

function PreviewBody({ preview, name }: { preview: FilePreview; name: string }) {
  const kind = previewKindOfFile(name);
  switch (preview.state) {
    case "text":
      if (preview.text === "") return <p className="muted">{t("fileLibrary.emptyFile")}</p>;
      // Half a page would look broken in a way the file is not.
      if (kind && !preview.truncated)
        return (
          <div className="rr-blocks">
            <PreviewCard source={preview.text} kind={kind} open={false} />
          </div>
        );
      return (
        <>
          {preview.truncated && <p className="muted">{t("fileLibrary.truncated", { size: formatBytes(preview.size) })}</p>}
          <pre className="file-library-text mono selectable" role="region" tabIndex={0} aria-label={t("fileLibrary.content")}>
            {preview.text}
          </pre>
        </>
      );
    case "not_text":
      return (
        <EmptyState compact title={t("fileLibrary.notText")}>
          <p>{t("fileLibrary.notTextBody", { size: formatBytes(preview.size) })}</p>
        </EmptyState>
      );
    case "sensitive":
      return (
        <EmptyState compact title={t("fileLibrary.sensitive")}>
          <p>{t("fileLibrary.sensitiveBody")}</p>
        </EmptyState>
      );
    case "missing":
      return (
        <EmptyState compact title={t("fileLibrary.missing")}>
          <p>{t("fileLibrary.missingBody")}</p>
        </EmptyState>
      );
    case "unreadable":
      return (
        <EmptyState compact title={t("fileLibrary.previewFailed")}>
          <p className="selectable">{preview.reason}</p>
        </EmptyState>
      );
  }
}
