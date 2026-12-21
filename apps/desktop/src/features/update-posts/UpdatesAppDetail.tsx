import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { failText } from "@/components/LoadProblem";
import { Button, ErrorState, Panel, Skeleton, Status, Switch, type Tone } from "@/components/ui";
import type { AppEntry } from "@/lib/api-apps";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t, useT } from "@/lib/i18n";
import { useCompanies } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { DetailHeader, DetailLayout, DetailSection, InfoBlock } from "../marketplace/components";
import { AppLogo } from "../marketplace/apps/AppLogo";
import { UPDATE_POSTS_KEY, updatePostsApi, useUpdatePosts, type UpdateItem, type UpdatePost } from "./model";
import { UpdatePostDialog } from "./UpdatePostDialog";
import "./update-posts.css";

/** The app's own Marketplace page: connect channels and see what was posted. */
export function UpdatesAppDetail({ app, backTo }: { app: AppEntry; backTo: string }) {
  useT();
  const posts = useUpdatePosts();
  // `null`: connect a new channel.
  const [editing, setEditing] = useState<UpdatePost | null | undefined>(undefined);
  return (
    <DetailLayout
      backTo={backTo}
      header={
        <DetailHeader
          name={app.name}
          publisher={app.publisher}
          provenance={app.provenance}
          icon={<AppLogo id={app.id} name={app.name} category={app.category} />}
          summary={t("updatePosts.summary")}
          actions={
            <Button variant={posts.data?.length ? "secondary" : "primary"} disabled={!posts.data} onClick={() => setEditing(null)}>
              {t(posts.data?.length ? "updatePosts.connectAnother" : "updatePosts.connect")}
            </Button>
          }
        />
      }
      aside={
        <InfoBlock
          rows={[
            { label: t("marketplaceApps.infoPublisher"), value: app.publisher },
            { label: t("marketplaceApps.infoPrivacy"), value: app.privacy_url, href: app.privacy_url },
            { label: t("marketplaceApps.infoLicense"), value: app.license },
            { label: t("marketplaceApps.infoDocs"), value: app.docs_url, href: app.docs_url },
          ]}
        />
      }
    >
      {posts.error ? <ErrorState error={posts.error} title={t("updatePosts.loadFailed")} onRetry={() => void posts.refetch()} /> : !posts.data ? <Skeleton lines={3} /> : posts.data.map((p) => <UpdatePostPanel key={p.id} post={p} onEdit={() => setEditing(p)} />)}
      <DetailSection title={t("updatePosts.howTitle")}>
        <ul className="update-how">
          {["howOneWay", "howWhen", "howQuiet", "howPing", "howPrivate", "howSecret", "howPrice"].map((k) => (
            <li key={k}>{t(`updatePosts.${k}`)}</li>
          ))}
        </ul>
      </DetailSection>
      {editing !== undefined && <UpdatePostDialog post={editing} onClose={() => setEditing(undefined)} />}
    </DetailLayout>
  );
}

function stateOf(p: UpdatePost): { tone: Tone; text: string } {
  if (!p.enabled) return { tone: "neutral", text: t("updatePosts.off") };
  if (p.held_by === "refused") return { tone: "danger", text: t("updatePosts.held.refused") };
  if (p.held_by) return { tone: "warn", text: t(`updatePosts.held.${p.held_by}`, { time: p.blocked_until ? formatDateTime(p.blocked_until) : "" }) };
  if (p.last_posted_at) return { tone: "ok", text: t("updatePosts.lastPosted", { time: formatRelative(p.last_posted_at) }) };
  return { tone: "ok", text: t("updatePosts.nothingYet") };
}

function itemText(i: UpdateItem): string {
  const state = i.state === "skipped" && i.reason ? t(`updatePosts.reason.${i.reason}`) : t(`updatePosts.state.${i.state}`);
  return [t(`updatePosts.event.${i.event}`), i.label, formatRelative(i.at), state].join(" · ");
}

function UpdatePostPanel({ post, onEdit }: { post: UpdatePost; onEdit: () => void }) {
  const client = useQueryClient();
  const companies = useCompanies();
  const [removing, setRemoving] = useState(false);
  const refresh = () => void client.invalidateQueries({ queryKey: UPDATE_POSTS_KEY });
  const failed = (e: unknown) => toast("error", t("updatePosts.actionFailed"), failText(e));
  const toggle = useMutation({ mutationFn: (on: boolean) => updatePostsApi.setEnabled(post.id, on), onSettled: refresh, onError: failed });
  const test = useMutation({
    mutationFn: () => updatePostsApi.test(post.id),
    onSettled: refresh,
    onSuccess: () => toast("success", t("updatePosts.testSent"), t("updatePosts.testSentBody")),
    onError: failed,
  });
  const remove = useMutation({
    mutationFn: () => updatePostsApi.remove(post.id),
    onSettled: refresh,
    onSuccess: () => toast("success", t("updatePosts.removedToast", { name: post.name }), t("updatePosts.removedToastBody")),
    onError: (e) => {
      setRemoving(false);
      failed(e);
    },
  });
  return (
    <>
      <UpdatePostPanelView
        post={post}
        company={companies.data?.find((c) => c.id === post.company_id)?.name ?? null}
        busy={toggle.isPending || test.isPending || remove.isPending}
        testing={test.isPending}
        onToggle={(on) => toggle.mutate(on)}
        onTest={() => test.mutate()}
        onEdit={onEdit}
        onRemove={() => setRemoving(true)}
      />
      <ConfirmDialog open={removing} onClose={() => setRemoving(false)} onConfirm={() => remove.mutate()} title={t("updatePosts.removeTitle", { name: post.name })} confirmLabel={t("updatePosts.remove")} danger busy={remove.isPending}>
        <p>{t("updatePosts.removeBody")}</p>
      </ConfirmDialog>
    </>
  );
}

export interface UpdatePostPanelViewProps {
  post: UpdatePost;
  company: string | null;
  busy: boolean;
  testing: boolean;
  onToggle: (on: boolean) => void;
  onTest: () => void;
  onEdit: () => void;
  onRemove: () => void;
}

/** One channel, without its data: what the tests render. Text from GitHub is plain text. */
export function UpdatePostPanelView({ post: p, company, busy, testing, onToggle, onTest, onEdit, onRemove }: UpdatePostPanelViewProps) {
  const state = stateOf(p);
  const about = [...p.repositories.map((r) => r.full_name), ...(company ? [company] : [])];
  return (
    <Panel title={p.name} actions={<Switch checked={p.enabled} disabled={busy} onChange={onToggle} label={t("updatePosts.on")} />}>
      <div className="stack">
        <p className="update-line">
          <Status tone={state.tone}>{state.text}</Status>
          {p.waiting > 0 && <span className="muted">{t("updatePosts.waitingCount", { count: p.waiting })}</span>}
        </p>
        {p.enabled && p.last_error && <p className="tone-warn selectable">{p.last_error}</p>}
        <p>
          {about.join(", ")}
          <br />
          <span className="muted">{p.events.map((e) => t(`updatePosts.event.${e}`)).join(" · ")}</span>
        </p>
        {p.enabled &&
          p.repositories.map((r) => {
            const limited = r.rate_limited_until && new Date(r.rate_limited_until) > new Date();
            const problem = r.is_private && !r.private_ok ? t("updatePosts.nowPrivate") : limited ? t("updatePosts.githubLimited", { time: formatDateTime(r.rate_limited_until!) }) : r.last_error;
            return problem ? (
              <p key={r.repository_id} className="tone-warn selectable">
                {r.full_name}: {problem}
              </p>
            ) : null;
          })}
        <div className="toolbar">
          <Button busy={testing} disabled={busy} onClick={onTest}>
            {t("updatePosts.test")}
          </Button>
          <Button variant="ghost" disabled={busy} onClick={onEdit}>
            {t("updatePosts.change")}
          </Button>
          <Button variant="danger-quiet" disabled={busy} onClick={onRemove}>
            {t("updatePosts.remove")}
          </Button>
        </div>
        {p.recent.length > 0 && (
          <details>
            <summary>{t("updatePosts.recent")}</summary>
            <ul className="plain-list update-recent">
              {p.recent.map((i, n) => (
                <li key={n}>{itemText(i)}</li>
              ))}
            </ul>
          </details>
        )}
      </div>
    </Panel>
  );
}
