import { useQuery } from "@tanstack/react-query";
import { FileText, ImageOff } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { ErrorState, Skeleton } from "@/components/ui";
import { attachmentsApi, type Attachment } from "@/lib/api-attachments";
import { base64ToText, pictureUrl } from "@/lib/attachments";
import { formatBytes } from "@/lib/format";
import { t } from "@/lib/i18n";
import "./attachments.css";

const contentOf = (a: Attachment) => ({
  queryKey: ["attachments", "content", a.id],
  queryFn: () => attachmentsApi.open(a.id),
  staleTime: Infinity, // an attachment never changes
});

/** The files on a message that was sent. Text files open in a plain viewer; nothing is ever run. */
export function MessageFiles({ files }: { files: readonly Attachment[] }) {
  const [open, setOpen] = useState<Attachment | null>(null);
  if (files.length === 0) return null;
  return (
    <>
      <ul className="attach-sent" aria-label={t("attachments.listLabel")}>
        {files.map((a) => (
          <li key={a.id}>
            <button type="button" className="attach-open" onClick={() => setOpen(a)} aria-label={t("attachments.open", { name: a.name })}>
              {a.kind === "image" ? <Picture file={a} /> : <TextChip file={a} />}
            </button>
          </li>
        ))}
      </ul>
      {open && (
        <Dialog open onClose={() => setOpen(null)} title={open.name} description={formatBytes(open.size_bytes)} size="lg">
          <Viewer file={open} />
        </Dialog>
      )}
    </>
  );
}

function Picture({ file }: { file: Attachment }) {
  const content = useQuery(contentOf(file));
  if (content.isPending) return <span className="attach-picture is-empty" />;
  if (!content.data?.data) {
    return (
      <span className="attach-picture is-empty">
        <ImageOff size={16} aria-hidden />
      </span>
    );
  }
  return <img className="attach-picture" src={pictureUrl(file, content.data.data)} alt="" />;
}

function TextChip({ file }: { file: Attachment }) {
  return (
    <span className="attach-item">
      <span className="attach-thumb" aria-hidden>
        <FileText size={16} />
      </span>
      <span className="attach-text">
        <span className="attach-name">{file.name}</span>
        <span className="attach-meta">{formatBytes(file.size_bytes)}</span>
      </span>
    </span>
  );
}

function Viewer({ file }: { file: Attachment }) {
  const content = useQuery(contentOf(file));
  if (content.error) return <ErrorState compact error={content.error} title={t("attachments.openFailed")} onRetry={() => void content.refetch()} />;
  if (!content.data) return <Skeleton lines={4} />;
  if (content.data.data === null) return <p className="muted">{t("attachments.gone")}</p>;
  if (file.kind === "image") return <img className="attach-full" src={pictureUrl(file, content.data.data)} alt={file.name} />;
  return <pre className="attach-source selectable">{base64ToText(content.data.data)}</pre>;
}
