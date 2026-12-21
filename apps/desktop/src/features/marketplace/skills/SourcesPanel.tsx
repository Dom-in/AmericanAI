/**
 * Where third-party skills come from. The owner adds and removes sources;
 * every change is authorised and audited by the app. No source is set up by
 * default, and the suggested ones are only offered, labelled third-party.
 * Refreshing a source only lists what it offers; adding a skill from it
 * goes through review.
 */
import { useMutation, useQuery } from "@tanstack/react-query";
import { RefreshCw, Trash2 } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, Field, IconButton, Panel, Switch } from "@/components/ui";
import { formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { marketKeys, skillMarketApi, type SkillSource, type SourceKind } from "./api";
import { useRefreshSkills } from "./actions";

const KINDS: SourceKind[] = ["git", "http_index", "local_folder", "archive"];

export function SourcesPanel({ sources }: { sources: SkillSource[] }) {
  const t = useT();
  const suggested = useQuery({ queryKey: marketKeys.suggested, queryFn: skillMarketApi.suggestedSources });
  const offered = (suggested.data ?? []).filter((s) => !sources.some((x) => x.location === s.location));
  return (
    <Panel title={t("marketplaceSkills.sources")}>
      <p className="muted">{t("marketplaceSkills.sourcesBody")}</p>
      {sources.length === 0 ? (
        <p className="muted">{t("marketplaceSkills.noSources")}</p>
      ) : (
        <ul className="skill-sources">
          {sources.map((s) => (
            <SourceRow key={s.id} source={s} />
          ))}
        </ul>
      )}
      <AddSourceForm />
      {offered.length > 0 && (
        <div className="skill-suggested">
          <h3 className="skill-subhead">{t("marketplaceSkills.suggested")}</h3>
          <p className="muted">{t("marketplaceSkills.suggestedBody")}</p>
          <ul className="skill-sources">
            {offered.map((s) => (
              <SuggestedRow key={s.location} name={s.name} kind={s.kind} location={s.location} license={s.license} publisher={s.publisher} />
            ))}
          </ul>
        </div>
      )}
    </Panel>
  );
}

function SourceRow({ source }: { source: SkillSource }) {
  const t = useT();
  const refresh = useRefreshSkills();
  const [confirm, setConfirm] = useState(false);
  const fetchList = useMutation({
    mutationFn: () => skillMarketApi.refreshSource(source.id),
    onSuccess: (r) => {
      refresh();
      toast(r.problems.length ? "info" : "success", t("marketplaceSkills.refreshed", { name: source.name, count: r.available.length }), r.problems.slice(0, 3).join("\n") || undefined);
    },
    onError: (err) => {
      refresh();
      toast("error", t("marketplaceSkills.refreshFailed", { name: source.name }), err.message);
    },
  });
  const toggle = useMutation({
    mutationFn: (on: boolean) => skillMarketApi.setSourceEnabled(source.id, on),
    onSuccess: refresh,
    onError: (err) => toast("error", t("marketplaceSkills.sourceNotChanged"), err.message),
  });
  const remove = useMutation({
    mutationFn: () => skillMarketApi.removeSource(source.id),
    onSuccess: () => {
      setConfirm(false);
      refresh();
      toast("success", t("marketplaceSkills.sourceRemoved", { name: source.name }));
    },
    onError: (err) => toast("error", t("marketplaceSkills.sourceNotChanged"), err.message),
  });
  return (
    <li className="skill-source">
      <div className="skill-source-main">
        <strong>{source.name}</strong> <Badge>{t(`marketplaceSkills.kind.${source.kind}`)}</Badge> <Badge tone="warn">{t("marketplaceSkills.thirdParty")}</Badge>
        <div className="mono muted selectable">{source.location}</div>
        <div className="muted">
          {source.last_refreshed_at ? t("marketplaceSkills.lastRefreshed", { when: formatRelative(source.last_refreshed_at) }) : t("marketplaceSkills.neverRefreshed")}
          {source.last_error && <span className="skill-error"> {t("marketplaceSkills.lastError", { error: source.last_error })}</span>}
        </div>
      </div>
      <div className="skill-source-actions">
        <Switch compact checked={source.enabled} label={t("marketplaceSkills.sourceEnabled", { name: source.name })} disabled={toggle.isPending} onChange={(on) => toggle.mutate(on)} />
        <Button size="sm" icon={RefreshCw} busy={fetchList.isPending} why={!source.enabled && t("whyOff.sourceOff")} onClick={() => fetchList.mutate()}>
          {t("marketplaceSkills.refresh")}
        </Button>
        <IconButton icon={Trash2} label={t("marketplaceSkills.removeSource", { name: source.name })} onClick={() => setConfirm(true)} />
      </div>
      <ConfirmDialog open={confirm} onClose={() => setConfirm(false)} onConfirm={() => remove.mutate()} title={t("marketplaceSkills.removeSourceTitle", { name: source.name })} confirmLabel={t("marketplaceSkills.removeSourceConfirm")} danger busy={remove.isPending}>
        <p>{t("marketplaceSkills.removeSourceBody")}</p>
      </ConfirmDialog>
    </li>
  );
}

function SuggestedRow({ name, kind, location, license, publisher }: { name: string; kind: SourceKind; location: string; license: string; publisher: string }) {
  const t = useT();
  const refresh = useRefreshSkills();
  const add = useMutation({
    mutationFn: () => skillMarketApi.addSource(name, kind, location),
    onSuccess: () => {
      refresh();
      toast("success", t("marketplaceSkills.sourceAdded", { name }));
    },
    onError: (err) => toast("error", t("marketplaceSkills.sourceNotAdded"), err.message),
  });
  return (
    <li className="skill-source">
      <div className="skill-source-main">
        <strong>{name}</strong> <Badge tone="warn">{t("marketplaceSkills.thirdParty")}</Badge> <span className="muted">{t("marketplaceSkills.suggestedBy", { publisher, license })}</span>
        <div className="mono muted selectable">{location}</div>
      </div>
      <div className="skill-source-actions">
        <Button size="sm" busy={add.isPending} onClick={() => add.mutate()}>
          {t("marketplaceSkills.addSource")}
        </Button>
      </div>
    </li>
  );
}

function AddSourceForm() {
  const t = useT();
  const refresh = useRefreshSkills();
  const [name, setName] = useState("");
  const [kind, setKind] = useState<SourceKind>("git");
  const [location, setLocation] = useState("");
  const add = useMutation({
    mutationFn: () => skillMarketApi.addSource(name.trim(), kind, location.trim()),
    onSuccess: (s) => {
      refresh();
      setName("");
      setLocation("");
      toast("success", t("marketplaceSkills.sourceAdded", { name: s.name }));
    },
    onError: (err) => toast("error", t("marketplaceSkills.sourceNotAdded"), err.message),
  });
  return (
    <form
      className="skill-source-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (name.trim() && location.trim()) add.mutate();
      }}
    >
      <h3 className="skill-subhead">{t("marketplaceSkills.addSourceTitle")}</h3>
      <Field label={t("marketplaceSkills.sourceName")}>{(p) => <input {...p} value={name} onChange={(e) => setName(e.target.value)} />}</Field>
      <Field label={t("marketplaceSkills.sourceKind")}>
        {(p) => (
          <select {...p} value={kind} onChange={(e) => setKind(e.target.value as SourceKind)}>
            {KINDS.map((k) => (
              <option key={k} value={k}>
                {t(`marketplaceSkills.kind.${k}`)}
              </option>
            ))}
          </select>
        )}
      </Field>
      <Field label={t("marketplaceSkills.sourceLocation")} hint={t(`marketplaceSkills.kindHint.${kind}`)}>
        {(p) => <input {...p} className="mono" value={location} onChange={(e) => setLocation(e.target.value)} />}
      </Field>
      <Button type="submit" busy={add.isPending} disabled={!name.trim() || !location.trim()}>
        {t("marketplaceSkills.addSource")}
      </Button>
    </form>
  );
}
