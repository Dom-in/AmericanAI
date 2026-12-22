import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link } from "react-router";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { repositoriesApi } from "@/lib/api-repositories";
import { queryKeys } from "@/lib/events";
import { t, useT } from "@/lib/i18n";
import { useCompanies } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { formOf, nextProblem, REPOSITORY_EVENTS, toggleEvent, toggleRepository, toInput, UPDATE_POSTS_KEY, updatePostsApi, wantsWork, WORK_EVENTS, type UpdateEvent, type UpdateForm, type UpdatePost } from "./model";

/** How to get an address, on Discord's own help site. */
const HELP_URL = "https://support.discord.com/hc/en-us/articles/228383668-Intro-to-Webhooks";

/**
 * Connect a channel, or change one (`post`). Mounted only while open, so the
 * pasted address is gone when it closes; a stored one is never shown.
 */
export function UpdatePostDialog({ post, onClose }: { post: UpdatePost | null; onClose: () => void }) {
  useT();
  const client = useQueryClient();
  const companies = useCompanies();
  const repositories = useQuery({ queryKey: [...queryKeys.repositories, "update-posts"], queryFn: repositoriesApi.listRepositories });
  const [form, setForm] = useState<UpdateForm>(() => formOf(post, t("updatePosts.defaultName")));
  const chosen = Object.keys(form.repositories);
  const privacy = useQueries({
    queries: chosen.map((id) => ({ queryKey: [...UPDATE_POSTS_KEY, "private", id], queryFn: () => updatePostsApi.isPrivate(id), retry: false })),
  });
  const isPrivate = (id: string) => privacy[chosen.indexOf(id)]?.data;
  const privacyError = privacy.find((q) => q.error);
  const problem = nextProblem(form, post !== null, isPrivate);
  const save = useMutation({
    mutationFn: () => (post ? updatePostsApi.update(post.id, toInput(form)) : updatePostsApi.create(toInput(form))),
    onSuccess: (saved) => {
      void client.invalidateQueries({ queryKey: UPDATE_POSTS_KEY });
      toast("success", t(post ? "updatePosts.savedToast" : "updatePosts.connectedToast", { name: saved.name }), post ? undefined : t("updatePosts.connectedToastBody"));
      onClose();
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!problem) save.mutate();
  };
  const event = (ev: UpdateEvent) => (
    <label key={ev} className="check-row">
      <input type="checkbox" checked={form.events.includes(ev)} onChange={(e) => setForm((f) => toggleEvent(f, ev, e.target.checked))} />
      {t(`updatePosts.event.${ev}`)}
    </label>
  );

  return (
    <Dialog
      open
      onClose={onClose}
      title={t(post ? "updatePosts.editTitle" : "updatePosts.connectTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="update-post" busy={save.isPending} disabled={problem !== null}>
            {t(post ? "common.save" : "updatePosts.connect")}
          </Button>
        </>
      }
    >
      <form id="update-post" className="form" onSubmit={submit} autoComplete="off">
        <Field
          label={t("updatePosts.address")}
          optional={post !== null}
          hint={
            <>
              {t(post ? "updatePosts.addressKeep" : "updatePosts.addressHint")}{" "}
              <a href={HELP_URL} target="_blank" rel="noreferrer noopener">
                {t("updatePosts.addressHelp")}
              </a>
            </>
          }
        >
          {(p) => <input className="input mono" type="password" autoComplete="off" spellCheck={false} value={form.address} onChange={(e) => setForm((f) => ({ ...f, address: e.target.value }))} {...p} />}
        </Field>

        <fieldset className="fieldset">
          <legend>{t("updatePosts.repositories")}</legend>
          {repositories.error && <ErrorState compact error={repositories.error} title={t("updatePosts.repositoriesFailed")} onRetry={() => void repositories.refetch()} />}
          {repositories.data?.length === 0 && (
            <p className="muted">
              {t("updatePosts.noRepositories")} <Link to="/repositories">{t("updatePosts.openRepositories")}</Link>
            </p>
          )}
          <div className="check-list">
            {repositories.data?.map((r) => (
              <label key={r.repository_id}>
                {/* Read from GitHub's own lists: a repository elsewhere is switched off, with the reason. */}
                <input type="checkbox" checked={r.repository_id in form.repositories} disabled={r.provider === "forgejo"} onChange={(e) => setForm((f) => toggleRepository(f, r.repository_id, e.target.checked))} />
                {r.full_name}
                {r.provider === "forgejo" && <span className="muted"> · {t("forgejoAccount.why.channels")}</span>}
              </label>
            ))}
          </div>
          {repositories.data
            ?.filter((r) => isPrivate(r.repository_id))
            .map((r) => (
              <div key={r.repository_id} className="market-warning">
                <p>{t("updatePosts.privateWarning", { name: r.full_name })}</p>
                <label className="check-row">
                  <input type="checkbox" checked={form.repositories[r.repository_id] ?? false} onChange={(e) => setForm((f) => ({ ...f, repositories: { ...f.repositories, [r.repository_id]: e.target.checked } }))} />
                  {t("updatePosts.privateYes", { name: r.full_name })}
                </label>
              </div>
            ))}
          {privacyError && <ErrorState compact error={privacyError.error} title={t("updatePosts.privacyFailed")} onRetry={() => void privacyError.refetch()} />}
        </fieldset>

        <fieldset className="fieldset">
          <legend>{t("updatePosts.what")}</legend>
          {REPOSITORY_EVENTS.map(event)}
        </fieldset>

        <fieldset className="fieldset">
          <legend>{t("updatePosts.work")}</legend>
          {WORK_EVENTS.map(event)}
          {wantsWork(form) && (
            <Field label={t("updatePosts.company")} hint={t("updatePosts.workHint")}>
              {(p) => (
                <select className="select" value={form.company} onChange={(e) => setForm((f) => ({ ...f, company: e.target.value }))} {...p}>
                  <option value="">{t("updatePosts.chooseCompany")}</option>
                  {companies.data?.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          )}
        </fieldset>

        <Field label={t("updatePosts.name")}>{(p) => <input className="input" value={form.name} maxLength={80} onChange={(e) => setForm((f) => ({ ...f, name: e.target.value }))} {...p} />}</Field>
        {problem && (
          <p className="muted" role="status">
            {t(`updatePosts.${problem}`)}
          </p>
        )}
        {save.error && <ErrorState compact error={save.error} title={t("updatePosts.saveFailed")} />}
      </form>
    </Dialog>
  );
}
