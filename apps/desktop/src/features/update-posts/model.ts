/**
 * Updates posted to Discord channels (aai-app update_posts). Mirrors the
 * backend types, builds the input it takes and says what the form still needs.
 * The backend checks everything again.
 */
import { useQuery } from "@tanstack/react-query";
import { call, type CompanyId, type IsoDateTime, type Uuid } from "@/lib/api";
import { queryKeys } from "@/lib/events";

/** Id of the app in the Marketplace's list. */
export const UPDATES_APP_ID = "discord-updates";

export const REPOSITORY_EVENTS = ["pr_opened", "pr_merged", "checks_failed", "checks_fixed", "release", "issue_opened"] as const;
export const WORK_EVENTS = ["task_finished", "needs_you"] as const;
/** `UpdateEvent`. */
export type UpdateEvent = (typeof REPOSITORY_EVENTS)[number] | (typeof WORK_EVENTS)[number];

export const ITEM_STATES = ["queued", "sending", "posted", "skipped", "unknown"] as const;
export const SKIP_REASONS = ["switched_off", "private", "too_old", "too_many", "no_longer_waiting", "rejected"] as const;
export const HELD_BY = ["emergency_stop", "refused", "waiting", "quiet_hours"] as const;

/** `ItemView`. `label` holds names from GitHub: show it as plain text. */
export interface UpdateItem {
  event: UpdateEvent;
  label: string;
  at: IsoDateTime;
  state: (typeof ITEM_STATES)[number];
  reason: (typeof SKIP_REASONS)[number] | null;
}

/** `UpdateRepositoryView`. */
export interface UpdateRepository {
  repository_id: Uuid;
  full_name: string;
  is_private: boolean | null;
  private_ok: boolean;
  last_checked_at: IsoDateTime | null;
  rate_limited_until: IsoDateTime | null;
  last_error: string | null;
}

/** `UpdatePostView`. The webhook address is never part of it. */
export interface UpdatePost {
  id: Uuid;
  name: string;
  enabled: boolean;
  events: UpdateEvent[];
  company_id: CompanyId | null;
  repositories: UpdateRepository[];
  held_by: (typeof HELD_BY)[number] | null;
  blocked_until: IsoDateTime | null;
  waiting: number;
  last_posted_at: IsoDateTime | null;
  last_error: string | null;
  recent: UpdateItem[];
}

/** `UpdatePostInput`. */
export interface UpdatePostInput {
  name: string;
  /** `null` keeps the stored one. */
  address: string | null;
  repositories: { repository_id: Uuid; private_ok: boolean }[];
  events: UpdateEvent[];
  company_id: CompanyId | null;
}

export const updatePostsApi = {
  list: () => call<UpdatePost[]>("update_posts_list"),
  create: (input: UpdatePostInput) => call<UpdatePost>("update_post_create", { input }),
  update: (id: Uuid, input: UpdatePostInput) => call<UpdatePost>("update_post_update", { id, input }),
  setEnabled: (id: Uuid, enabled: boolean) => call<UpdatePost>("update_post_set_enabled", { id, enabled }),
  remove: (id: Uuid) => call<null>("update_post_remove", { id }),
  test: (id: Uuid) => call<UpdatePost>("update_post_test", { id }),
  isPrivate: (id: Uuid) => call<boolean>("update_post_repository_private", { id }),
} as const;

/** Under `extensions`, so the Marketplace's own refreshes reach it. */
export const UPDATE_POSTS_KEY = [...queryKeys.extensions, "update-posts"] as const;

/** Posting publishes no event: read again at about the pace the backend works. */
export const useUpdatePosts = () => useQuery({ queryKey: UPDATE_POSTS_KEY, queryFn: updatePostsApi.list, refetchInterval: 60_000 });

export interface UpdateForm {
  name: string;
  address: string;
  /** Chosen repositories, with the separate yes for a private one. */
  repositories: Record<string, boolean>;
  events: UpdateEvent[];
  company: string;
}

export function formOf(post: UpdatePost | null, name: string): UpdateForm {
  if (!post) return { name, address: "", repositories: {}, events: ["pr_merged", "checks_failed", "checks_fixed", "release"], company: "" };
  return {
    name: post.name,
    address: "",
    repositories: Object.fromEntries(post.repositories.map((r) => [r.repository_id, r.private_ok])),
    events: post.events,
    company: post.company_id ?? "",
  };
}

const isWork = (e: UpdateEvent) => (WORK_EVENTS as readonly string[]).includes(e);
export const wantsWork = (f: UpdateForm) => f.events.some(isWork);

export function toggleEvent(f: UpdateForm, event: UpdateEvent, on: boolean): UpdateForm {
  return { ...f, events: on ? [...f.events.filter((e) => e !== event), event] : f.events.filter((e) => e !== event) };
}

export function toggleRepository(f: UpdateForm, id: string, on: boolean): UpdateForm {
  const repositories = { ...f.repositories };
  if (on) repositories[id] = false;
  else delete repositories[id];
  return { ...f, repositories };
}

/** Discord's own hosts, as the backend takes them. */
const ADDRESS = /^https:\/\/((ptb|canary)\.)?discord(app)?\.com\/api\/(v\d+\/)?webhooks\/\d{15,20}\/[\w-]{40,120}$/i;

/**
 * i18n key (namespace `updatePosts`) of the next thing that is missing, in
 * form order, or `null`. `isPrivate` is `undefined` while GitHub is asked.
 */
export function nextProblem(f: UpdateForm, editing: boolean, isPrivate: (id: string) => boolean | undefined): string | null {
  const repositories = Object.entries(f.repositories);
  const code = f.events.some((e) => !isWork(e));
  const address = f.address.trim();
  if (!address && !editing) return "needAddress";
  if (address && !ADDRESS.test(address)) return "badAddress";
  if (repositories.length === 0 && (code || f.events.length === 0)) return "needRepository";
  if (f.events.length === 0 || (repositories.length > 0 && !code)) return "needEvent";
  if (repositories.some(([id]) => isPrivate(id) === undefined)) return "askingGitHub";
  if (repositories.some(([id, ok]) => isPrivate(id) && !ok)) return "needPrivate";
  if (wantsWork(f) && !f.company) return "needCompany";
  if (!f.name.trim()) return "needName";
  return null;
}

export function toInput(f: UpdateForm): UpdatePostInput {
  return {
    name: f.name.trim(),
    address: f.address.trim() || null,
    repositories: Object.entries(f.repositories).map(([repository_id, private_ok]) => ({ repository_id, private_ok })),
    events: f.events,
    company_id: wantsWork(f) ? f.company : null,
  };
}
