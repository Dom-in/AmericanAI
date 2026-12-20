/**
 * Comment on passages of a text an employee wrote (a plan, a report) and send
 * every comment together as one note. Wrap the rendered text in it and say what
 * sending does (`onSend`, `hint`).
 *
 * For a text that belongs to a task or run, use `OwnerNoteComments`, which
 * sends an owner note. Comments are guidance: they grant nothing.
 */
import { MessageSquarePlus, Pencil, Send, Trash2 } from "lucide-react";
import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { Button, Field, IconButton } from "@/components/ui";
import { MAX_NOTE_CHARS } from "@/lib/api-steer";
import { plural, useT } from "@/lib/i18n";
import { cleanQuote, commentDrafts, composeNote, fitsInNote, noteLength, pickable, type PassageComment } from "./logic";
import { selectionSpot, takeSelection } from "./selection";
import "./passage-comments.css";

export interface PassageCommentsProps {
  /** Names this text. Comments not sent yet are kept under it until the app closes. */
  id: string;
  /** What the text is, named in the note, such as "Plan" or the task's title. */
  title: string;
  /** The parts of the text, for choosing one without selecting (keyboard, screen reader). */
  passages: readonly string[];
  /** Sends the note. Reject to keep the comments; the caller shows the error. */
  onSend: (note: string) => Promise<unknown>;
  /** What sending does, in one sentence. */
  hint: string;
  disabled?: boolean;
  children: ReactNode;
}

/** The comment being written. `quote`: undefined while the person picks a part from the list. */
interface Editing {
  id: number | null;
  quote: string | null | undefined;
  pick: string;
  text: string;
}

export function PassageComments({ id, title, passages, onSend, hint, disabled = false, children }: PassageCommentsProps) {
  const t = useT();
  const host = useRef<HTMLDivElement>(null);
  const root = useRef<HTMLDivElement>(null);
  const [spot, setSpot] = useState<{ top: number; left: number } | null>(null);
  const [editing, setEditing] = useState<Editing | null>(null);
  const [sending, setSending] = useState(false);
  const list = useSyncExternalStore(commentDrafts.subscribe, () => commentDrafts.of(id), () => commentDrafts.of(id));
  const off = disabled || sending;

  useEffect(() => {
    if (off) {
      setSpot(null);
      return;
    }
    const look = () => setSpot(root.current && host.current ? selectionSpot(root.current, host.current) : null);
    document.addEventListener("selectionchange", look);
    return () => document.removeEventListener("selectionchange", look);
  }, [off]);

  const commentOnSelection = () => {
    const quote = root.current ? cleanQuote(takeSelection(root.current) ?? "") : "";
    setSpot(null);
    // Text already typed is kept and moves to the new passage.
    if (quote) setEditing((e) => ({ id: null, quote, pick: "", text: e && e.id === null ? e.text : "" }));
  };

  const save = (e: Editing) => {
    if (!e.text.trim()) return;
    if (e.id !== null) commentDrafts.edit(id, e.id, e.text);
    else commentDrafts.add(id, e.quote === undefined ? e.pick || null : e.quote, e.text);
    setEditing(null);
  };

  const send = async () => {
    const sent = list;
    setSending(true);
    try {
      await onSend(composeNote(title, sent));
      commentDrafts.remove(id, sent.map((c) => c.id));
    } catch {
      // The caller has shown why; the comments stay so nothing typed is lost.
    } finally {
      setSending(false);
    }
  };

  return (
    <div className="passage-comments" ref={host}>
      <div ref={root}>{children}</div>
      {spot && (
        // preventDefault keeps the text selected while the button is pressed.
        <Button size="sm" variant="primary" icon={MessageSquarePlus} className="passage-comments-float" style={spot} onMouseDown={(e) => e.preventDefault()} onClick={commentOnSelection}>
          {t("passageComments.comment")}
        </Button>
      )}
      {editing ? (
        <CommentEditor key={editing.id ?? "new"} value={editing} passages={pickable(passages)} onChange={setEditing} onSave={save} onCancel={() => setEditing(null)} />
      ) : (
        !off && (
          <div className="passage-comments-start">
            <span className="faint">{t("passageComments.selectHint")}</span>
            <Button size="sm" variant="ghost" icon={MessageSquarePlus} onClick={() => setEditing({ id: null, quote: undefined, pick: "", text: "" })}>
              {t("passageComments.add")}
            </Button>
          </div>
        )
      )}
      {list.length > 0 && (
        <CommentList
          list={list}
          note={composeNote(title, list)}
          hint={hint}
          disabled={disabled}
          writing={editing !== null}
          sending={sending}
          onEdit={(c) => setEditing({ id: c.id, quote: c.quote, pick: "", text: c.text })}
          onRemove={(c) => {
            commentDrafts.remove(id, [c.id]);
            if (editing?.id === c.id) setEditing(null);
          }}
          onSend={() => void send()}
        />
      )}
    </div>
  );
}

function CommentEditor({ value, passages, onChange, onSave, onCancel }: { value: Editing; passages: string[]; onChange: (e: Editing) => void; onSave: (e: Editing) => void; onCancel: () => void }) {
  const t = useT();
  return (
    <form
      className="passage-comments-editor"
      onSubmit={(e) => {
        e.preventDefault();
        onSave(value);
      }}
    >
      {value.quote && <blockquote className="passage-comments-quote">{value.quote}</blockquote>}
      {value.quote === undefined && (
        <Field label={t("passageComments.which")}>
          {(p) => (
            <select className="select" value={value.pick} onChange={(e) => onChange({ ...value, pick: e.target.value })} {...p}>
              <option value="">{t("passageComments.whole")}</option>
              {passages.map((text) => (
                <option key={text} value={text}>
                  {text.length > 90 ? `${text.slice(0, 90)}…` : text}
                </option>
              ))}
            </select>
          )}
        </Field>
      )}
      <Field label={t("passageComments.label")}>
        {(p) => (
          <textarea
            className="textarea"
            rows={2}
            autoFocus
            value={value.text}
            placeholder={t("passageComments.placeholder")}
            onChange={(e) => onChange({ ...value, text: e.target.value })}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
                e.preventDefault();
                onSave(value);
              }
            }}
            {...p}
          />
        )}
      </Field>
      <div className="passage-comments-actions">
        <Button type="submit" size="sm" disabled={!value.text.trim()}>
          {value.id === null ? t("passageComments.save") : t("common.save")}
        </Button>
        <Button size="sm" variant="ghost" onClick={onCancel}>
          {t("common.cancel")}
        </Button>
      </div>
    </form>
  );
}

export interface CommentListProps {
  list: readonly PassageComment[];
  note: string;
  hint: string;
  disabled: boolean;
  /** A comment is open in the editor: it must be added or cancelled before sending, so it is not left behind. */
  writing: boolean;
  sending: boolean;
  onEdit: (c: PassageComment) => void;
  onRemove: (c: PassageComment) => void;
  onSend: () => void;
}

export function CommentList({ list, note, hint, disabled, writing, sending, onEdit, onRemove, onSend }: CommentListProps) {
  const t = useT();
  const fits = fitsInNote(note);
  return (
    <section className="passage-comments-list" aria-label={plural("passageComments.waiting", list.length)}>
      <p className="passage-comments-count">{plural("passageComments.waiting", list.length)}</p>
      <ol>
        {list.map((c, i) => (
          <li key={c.id}>
            <div className="passage-comments-item">
              {c.quote === null ? <p className="faint">{t("passageComments.whole")}</p> : <blockquote className="passage-comments-quote">{c.quote}</blockquote>}
              <p className="prose selectable">{c.text}</p>
            </div>
            <IconButton icon={Pencil} label={t("passageComments.editN", { number: i + 1 })} disabled={sending} onClick={() => onEdit(c)} />
            <IconButton icon={Trash2} label={t("passageComments.removeN", { number: i + 1 })} disabled={sending} onClick={() => onRemove(c)} />
          </li>
        ))}
      </ol>
      <p className={fits ? "faint" : "tone-danger"} aria-live="polite">
        {fits ? hint : t("passageComments.tooLong", { length: noteLength(note), max: MAX_NOTE_CHARS })}
      </p>
      <div className="passage-comments-actions">
        <Button variant="primary" size="sm" icon={Send} busy={sending} disabled={disabled || writing || !fits} onClick={onSend}>
          {plural("passageComments.send", list.length)}
        </Button>
      </div>
    </section>
  );
}
