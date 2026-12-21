import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Pencil, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog, Dialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Skeleton } from "@/components/ui";
import { knowledgeApi, type DocumentId, type KnowledgeDocument } from "@/lib/api-knowledge";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { audienceLabel, type Names } from "@/lib/knowledge";
import { toast } from "@/lib/toast";

/** One document as it is stored, as plain text: it may come from anywhere, so it is never rendered as markup. */
export function DocumentDialog({
  companyId,
  id,
  names,
  canEdit,
  onClose,
  onEdit,
}: {
  companyId: string;
  id: DocumentId;
  names: Names | undefined;
  canEdit: boolean;
  onClose: () => void;
  onEdit: (doc: KnowledgeDocument) => void;
}) {
  const client = useQueryClient();
  const [deleting, setDeleting] = useState(false);
  const doc = useQuery({ queryKey: queryKeys.knowledgeDocument(companyId, id), queryFn: () => knowledgeApi.document(companyId, id), gcTime: 0 });
  const remove = useMutation({
    mutationFn: () => knowledgeApi.remove(companyId, id),
    onSuccess: () => {
      toast("success", t("knowledge.deleted"));
      onClose();
    },
    onError: (e) => {
      setDeleting(false);
      toast("error", t("knowledge.notDeleted"), failText(e));
    },
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.knowledge(companyId) }),
  });
  const info = doc.data?.info;

  if (deleting)
    return (
      <ConfirmDialog open danger onClose={() => setDeleting(false)} onConfirm={() => remove.mutate()} busy={remove.isPending} title={t("knowledge.deleteTitle", { title: info?.title ?? "" })} confirmLabel={t("common.delete")}>
        <p>{t("knowledge.deleteBody")}</p>
      </ConfirmDialog>
    );
  return (
    <Dialog
      open
      size="lg"
      onClose={onClose}
      title={info?.title ?? t("knowledge.document")}
      description={info && t("knowledge.savedBy", { name: info.author, when: formatRelative(info.updated_at) })}
      footer={
        doc.data &&
        canEdit && (
          <>
            <Button variant="danger-quiet" icon={Trash2} onClick={() => setDeleting(true)}>
              {t("common.delete")}
            </Button>
            <Button variant="primary" icon={Pencil} onClick={() => onEdit(doc.data)} data-autofocus>
              {t("common.edit")}
            </Button>
          </>
        )
      }
    >
      {doc.error ? (
        <LoadProblem compact error={doc.error} title={t("knowledge.openFailed")} onRetry={() => void doc.refetch()} />
      ) : !doc.data ? (
        <Skeleton lines={6} />
      ) : (
        <>
          <p className="muted">
            {t("knowledge.whoReads")} {audienceLabel(doc.data.info.audience, names).text}
          </p>
          <pre className="knowledge-text selectable" tabIndex={0} aria-label={t("knowledge.text")}>
            {doc.data.body}
          </pre>
        </>
      )}
    </Dialog>
  );
}
