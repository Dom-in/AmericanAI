/**
 * Draft cards (aai-app draft_cards; src-tauri commands/draft_cards.rs): the owner changes the
 * outgoing text of a held call while approving it. Which text can change is decided in Rust,
 * and the edited call is checked again there before it is approved and run once.
 * Same mirroring rules as `api.ts`.
 */
import { call, type ApprovalId, type ApprovalOutcome, type IsoDateTime } from "./api";

export interface DraftField {
  /** The argument's name, such as `body`. */
  name: string;
  text: string;
}

export interface DraftCard {
  approval_id: ApprovalId;
  /** Digest of the request as shown; passed back when approving. */
  digest: string;
  /** Empty when the call has no outgoing text, or is already decided. */
  fields: DraftField[];
}

export interface DraftApproval {
  digest: string;
  /** New text by argument name; what is left out stays as it is. */
  texts: Record<string, string>;
  /** The review inbox's fingerprint, when decided there. */
  fingerprint: string | null;
  note: string | null;
}

export interface TextChange {
  name: string;
  before: string;
  after: string;
}

export interface DraftEdit {
  approval_id: ApprovalId;
  edited_at: IsoDateTime;
  changes: TextChange[];
}

export const draftCardsApi = {
  get: (id: ApprovalId) => call<DraftCard>("draft_card", { id }),
  approve: (id: ApprovalId, approval: DraftApproval) => call<ApprovalOutcome>("draft_card_approve", { id, approval }),
  edits: (ids: ApprovalId[]) => call<DraftEdit[]>("draft_edits", { ids }),
};
