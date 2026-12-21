/**
 * The Knowledge Base (aai-app knowledge.rs, aai-memory knowledge.rs): a company's
 * documents and who may read them. Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type DepartmentId, type EmployeeId, type IsoDateTime } from "./api";
import type { AttachmentRefusal } from "./api-attachments";
import { t } from "./i18n";

export type DocumentId = string;

/** `Audience`: serde `tag = "kind"`. `department: null` means it was deleted, so nobody. */
export type Audience = { kind: "company" } | { kind: "department"; department: DepartmentId | null } | { kind: "employees"; employees: EmployeeId[] };

/** `DocumentDraft`. */
export interface DocumentDraft {
  title: string;
  body: string;
  /** The file the text was taken from. */
  file_name: string | null;
  audience: Audience;
}

/** `DocumentInfo`. */
export interface DocumentInfo {
  id: DocumentId;
  title: string;
  file_name: string | null;
  audience: Audience;
  chars: number;
  version: number;
  author: string;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

/** `Document`. */
export interface KnowledgeDocument {
  info: DocumentInfo;
  body: string;
  /** Characters in each of the parts employees are given it in. */
  part_chars: number[];
}

/** `Source`: a document the app gave an employee parts of, as recorded. */
export interface KnowledgeSource {
  document: DocumentId;
  title: string;
  version: number;
  /** First and last part of each piece, from 1. */
  parts: [number, number][];
  /** The document now, against what was given. */
  state: "unchanged" | "changed" | "deleted";
  /** `null` once it is deleted. */
  saved_at: IsoDateTime | null;
  /** Another document has the same name. */
  same_name: boolean;
}

/** `Sources`. `hidden`: given too, but not for the person who looks. */
export interface AnswerSources {
  documents: KnowledgeSource[];
  hidden: number;
}

/** Stands in a work record where Knowledge Base text was that this person may not see (aai-app `NOT_SHOWN`). */
const NOT_SHOWN = "[Knowledge Base text: shown only to people who manage the company]";

/** What a tool returned, for showing. */
export const toolText = (content: string): string => (content === NOT_SHOWN ? t("knowledge.notShown") : content);

/** `KnowledgeOverview`: last changed first. */
export interface KnowledgeOverview {
  documents: DocumentInfo[];
  can_edit: boolean;
  max_title_chars: number;
  max_body_chars: number;
}

/** `PassageHit`. */
export interface PassageHit {
  document: DocumentId;
  title: string;
  part: number;
  parts: number;
  text: string;
  updated_at: IsoDateTime;
}

/** `SaveRefusal`: serde `tag = "reason"`. */
export type SaveRefusal =
  | { reason: "no_title" }
  | { reason: "title_too_long"; limit_chars: number }
  | { reason: "no_text" }
  | { reason: "too_long"; chars: number; limit_chars: number }
  | { reason: "holds_secret"; what: string }
  | { reason: "too_many"; limit: number }
  | { reason: "no_readers" }
  | { reason: "reader_not_found" }
  | { reason: "changed_meanwhile" };

/** `SaveOutcome`: serde `tag = "status"`. */
export type SaveOutcome = { status: "saved"; document: DocumentInfo; hidden_values: number } | { status: "refused"; refusal: SaveRefusal };

/** `OpenedFile`: serde `tag = "status"`. Nothing is stored yet. */
export type OpenedFile = { status: "text"; file_name: string; title: string; body: string } | { status: "refused"; refusal: AttachmentRefusal };

export interface KnowledgeSave {
  /** The document and the version that was edited; `null` adds one. */
  replacing: [DocumentId, number] | null;
  draft: DocumentDraft;
}

export const knowledgeApi = {
  overview: (companyId: CompanyId) => call<KnowledgeOverview>("knowledge_overview", { companyId }),
  document: (companyId: CompanyId, documentId: DocumentId) => call<KnowledgeDocument>("knowledge_document", { companyId, documentId }),
  search: (companyId: CompanyId, query: string) => call<PassageHit[]>("knowledge_search", { companyId, query }),
  save: (companyId: CompanyId, save: KnowledgeSave) => call<SaveOutcome>("knowledge_save", { companyId, save }),
  remove: (companyId: CompanyId, documentId: DocumentId) => call<void>("knowledge_delete", { companyId, documentId }),
  /** `data` is base64. */
  openFile: (name: string, data: string) => call<OpenedFile>("knowledge_open_file", { name, data }),
} as const;
