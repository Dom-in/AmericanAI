import { FileText, ImageIcon, LoaderCircle, Paperclip, TriangleAlert, X } from "lucide-react";
import { useRef } from "react";
import { IconButton, cx } from "@/components/ui";
import { ACCEPT, sendNotes } from "@/lib/attachments";
import { formatBytes } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Attachments } from "./useAttachments";
import "./attachments.css";

/** The composer's attach button: opens the file dialog. */
export function AttachButton({ attachments, disabled }: { attachments: Attachments; disabled?: boolean }) {
  const input = useRef<HTMLInputElement>(null);
  return (
    <>
      <IconButton icon={Paperclip} label={t("attachments.attach")} disabled={disabled} onClick={() => input.current?.click()} />
      <input
        ref={input}
        type="file"
        multiple
        hidden
        accept={ACCEPT}
        onChange={(e) => {
          attachments.add([...(e.target.files ?? [])]);
          e.target.value = ""; // picking the same file again must fire a change
        }}
      />
    </>
  );
}

/**
 * The picked files and what sending them means. Goes directly above the text
 * field; renders nothing while there is nothing to show or say.
 */
export function AttachmentTray({ attachments }: { attachments: Attachments }) {
  const { files, check, checkError, dragging } = attachments;
  const notes = check ? sendNotes(files, check) : [];
  if (files.length === 0 && !dragging && notes.length === 0 && !checkError) return null;
  return (
    <div className="attach-tray">
      {dragging && <p className="attach-drop">{t("attachments.dropHere")}</p>}
      {files.length > 0 && (
        <ul className="attach-list" aria-label={t("attachments.listLabel")}>
          {files.map((f) => (
            <li key={f.key} className={cx("attach-item", f.state === "failed" && "is-failed")}>
              <span className="attach-thumb" aria-hidden>
                {f.state === "adding" ? (
                  <LoaderCircle className="spin" size={16} />
                ) : f.state === "failed" ? (
                  <TriangleAlert size={16} />
                ) : f.preview ? (
                  <img src={f.preview} alt="" />
                ) : f.attachment?.kind === "image" ? (
                  <ImageIcon size={16} />
                ) : (
                  <FileText size={16} />
                )}
              </span>
              <span className="attach-text">
                <span className="attach-name" title={f.name}>
                  {f.name}
                </span>
                <span className="attach-meta">{f.state === "adding" ? t("attachments.adding") : (f.problem ?? formatBytes(f.size))}</span>
              </span>
              <IconButton icon={X} label={t("attachments.remove", { name: f.name })} onClick={() => attachments.remove(f.key)} />
            </li>
          ))}
        </ul>
      )}
      <div className="attach-notes" aria-live="polite">
        {notes.map((n) => (
          <p key={n.text} className={cx("attach-note", `is-${n.tone}`)}>
            {n.tone !== "info" && <TriangleAlert size={13} aria-hidden />}
            <span>{n.text}</span>
          </p>
        ))}
        {checkError && (
          <p className="attach-note is-block">
            <span>{t("attachments.checkFailed")}</span>
            <button type="button" className="link-btn" onClick={attachments.retryCheck}>
              {t("common.retry")}
            </button>
          </p>
        )}
      </div>
    </div>
  );
}
