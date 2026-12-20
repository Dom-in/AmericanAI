import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { draftCardsApi, type DraftEdit, type DraftField } from "@/lib/api-draft-cards";
import { queryKeys } from "@/lib/events";
import { changedTexts, hasBlank } from "./logic";

export interface DraftState {
  /** The text that may change; empty for most calls. */
  fields: readonly DraftField[];
  error: Error | null;
  /** Digest of the request the text belongs to. */
  digest: string;
  editing: boolean;
  /** What each box holds now. */
  texts: Readonly<Record<string, string>>;
  /** Only the texts that differ from the employee's. */
  changed: Readonly<Record<string, string>>;
  isChanged: boolean;
  /** A changed text is empty, so it cannot be sent. */
  isBlank: boolean;
  edit: () => void;
  setText: (name: string, text: string) => void;
  /** Back to the employee's text. */
  reset: () => void;
}

/** The outgoing text of one held call and the owner's changes to it, until it is decided. */
export function useDraftCard(approvalId: string): DraftState {
  const card = useQuery({ queryKey: [...queryKeys.approvals, "draft", approvalId], queryFn: () => draftCardsApi.get(approvalId) });
  // Kept with the id: one mounted card can move on to another request, whose text is not this one.
  const [own, setOwn] = useState<{ id: string; texts: Record<string, string> } | null>(null);
  const mine = own?.id === approvalId ? own : null;
  const fields = card.data?.fields ?? [];
  const texts = mine?.texts ?? {};
  const changed = changedTexts(fields, texts);
  return {
    fields,
    error: card.error,
    digest: card.data?.digest ?? "",
    editing: mine !== null,
    texts,
    changed,
    isChanged: Object.keys(changed).length > 0,
    isBlank: hasBlank(changed),
    edit: () => setOwn({ id: approvalId, texts: {} }),
    setText: (name, text) => setOwn({ id: approvalId, texts: { ...texts, [name]: text } }),
    reset: () => setOwn(null),
  };
}

/** Text before and after for the decided requests that were edited, by request. */
export function useDraftEdits(ids: string[]): { byId: ReadonlyMap<string, DraftEdit>; error: Error | null } {
  const edits = useQuery({ queryKey: [...queryKeys.approvals, "draft-edits", ids], queryFn: () => draftCardsApi.edits(ids), enabled: ids.length > 0 });
  return { byId: new Map((edits.data ?? []).map((e) => [e.approval_id, e])), error: edits.error };
}
