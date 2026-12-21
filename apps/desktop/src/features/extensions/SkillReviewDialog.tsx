import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Badge, Button, ErrorState, Field, Status } from "@/components/ui";
import { extensionsApi, type SkillReview } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { SEVERITY, VERSION_STATE, formatBytes, grantFrom, permissionItems, skillsRefusedFor } from "@/lib/extensions";
import { isOfficialPackage } from "@/features/marketplace/skills/logic";
import { toast } from "@/lib/toast";
import { plural, useT } from "@/lib/i18n";

/**
 * The owner's decision on one package version: what it contains, what the
 * scan found, what it asks for. Approval grants only the boxes ticked and is
 * bound to the content shown (its hash).
 */
export function SkillReviewDialog({ review, onClose, onApproved }: { review: SkillReview | null; onClose: () => void; onApproved?: (review: SkillReview) => void }) {
  const t = useT();
  const client = useQueryClient();
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  const [acknowledged, setAcknowledged] = useState(false);
  const [rejecting, setRejecting] = useState(false);
  const [reason, setReason] = useState("");
  const key = review ? `${review.package.id}@${review.version.version}` : "";
  useEffect(() => {
    setChosen(new Set());
    setAcknowledged(false);
    setRejecting(false);
    setReason("");
  }, [key]);

  const done = (message: string) => {
    void client.invalidateQueries({ queryKey: queryKeys.extensions });
    toast("success", message);
    onClose();
  };
  const approve = useMutation({
    mutationFn: (r: SkillReview) => extensionsApi.skillApprove(r.package.id, r.version.version, r.version.content_hash, grantFrom(r.version.requested, chosen), acknowledged),
    onSuccess: (pkg, r) => {
      done(t("extensions.installedToast", { name: pkg.name }));
      onApproved?.(r);
    },
  });
  const reject = useMutation({
    mutationFn: (r: SkillReview) => extensionsApi.skillReject(r.package.id, r.version.version, reason),
    onSuccess: () => done(t("extensions.rejectedToast")),
  });
  if (!review) return null;

  const v = review.version;
  const pending = v.state === "pending_review";
  const items = permissionItems(v.requested);
  const granted = grantFrom(v.requested, chosen);
  const refused = skillsRefusedFor(review.skills, granted.tools);
  const totalSize = v.files.reduce((n, f) => n + f.size, 0);
  const state = VERSION_STATE[v.state];
  // Only the app itself can give a package such an id, after checking its content.
  const official = isOfficialPackage(v.package_id);
  const busy = approve.isPending || reject.isPending;

  return (
    <Dialog
      open
      onClose={onClose}
      size="lg"
      title={t("extensions.reviewTitle", { name: v.manifest.name, version: v.version })}
      description={t(official ? "officialSkills.reviewDescription" : "extensions.reviewDescription")}
      footer={
        pending ? (
          rejecting ? (
            <>
              <Button variant="ghost" onClick={() => setRejecting(false)} disabled={busy}>
                {t("extensions.back")}
              </Button>
              <Button variant="danger" busy={reject.isPending} onClick={() => reject.mutate(review)}>
                {t("extensions.rejectDelete")}
              </Button>
            </>
          ) : (
            <>
              <Button variant="ghost" onClick={() => setRejecting(true)} disabled={busy}>
                {t("extensions.reject")}
              </Button>
              <Button variant="primary" busy={approve.isPending} why={review.serious_findings > 0 && !acknowledged && t("whyOff.readWarnings")} disabled={busy} onClick={() => approve.mutate(review)}>
                {t("extensions.approveInstall")}
              </Button>
            </>
          )
        ) : (
          <Button onClick={onClose}>{t("common.close")}</Button>
        )
      }
    >
      <div className="form">
        <dl className="dl">
          <dt>{t("extensions.state")}</dt>
          <dd>
            <Status tone={state.tone}>{state.label}</Status>
            {v.state_reason && <span className="muted"> · {v.state_reason}</span>}
          </dd>
          <dt>{t("extensions.publisher")}</dt>
          <dd>
            {official ? (
              <>
                {v.manifest.publisher} <Badge tone="ok">{t("marketplace.provenance.official")}</Badge> <span className="faint">{t("officialSkills.trust")}</span>
              </>
            ) : review.publisher.status === "verified" ? (
              <Badge tone="ok">{t("extensions.verified", { publisher: review.publisher.publisher })}</Badge>
            ) : (
              <>
                {v.manifest.publisher || t("extensions.notStated")} <Badge tone="warn">{t("extensions.unverified")}</Badge> <span className="faint">{review.publisher.reason}</span>
              </>
            )}
          </dd>
          <dt>{t("extensions.package")}</dt>
          <dd className="mono selectable">
            {v.package_id} {v.version}
            {v.inferred && !official && <span className="faint"> {t("extensions.bareFolder")}</span>}
          </dd>
          <dt>{t("extensions.description")}</dt>
          <dd className="selectable">{v.manifest.description || t("extensions.none")}</dd>
          <dt>{t("extensions.licence")}</dt>
          <dd>{v.manifest.license || t("extensions.notStated")}</dd>
          <dt>{t("extensions.copiedFrom")}</dt>
          <dd className="mono selectable">{v.origin}</dd>
          <dt>{t("extensions.content")}</dt>
          <dd>
            {plural("extensions.filesSize", v.files.length, { size: formatBytes(totalSize) })} <span className="mono faint selectable">{t("extensions.contentHash", { hash: v.content_hash.slice(0, 16) })}</span>
          </dd>
        </dl>

        {v.diff && (
          <section>
            <h3 className="list-label list-label-flush">{t("extensions.changesFrom", { version: v.diff.from_version })}</h3>
            <p className="selectable">{v.diff.summary}</p>
            {v.diff.downgrade && <p className="tone-warn">{t("extensions.olderVersion")}</p>}
            {permissionItems(v.diff.permissions_added).length > 0 && <p className="tone-warn">{t("extensions.newlyAsks", { items: permissionItems(v.diff.permissions_added).map((i) => i.label).join("; ") })}</p>}
          </section>
        )}

        <section>
          <h3 className="list-label list-label-flush">{t("extensions.skillsCount", { count: review.skills.length })}</h3>
          {review.skills.length === 0 ? (
            <p className="muted">{t("extensions.noSkills")}</p>
          ) : (
            <ul className="plain-list">
              {review.skills.map((s) => (
                <li key={s.skill.name}>
                  <strong>{s.skill.name}</strong> <span className="muted selectable">{s.description}</span>
                  {s.allowed_tools.length > 0 && <span className="faint"> · {t("extensions.namesToolsInline", { tools: s.allowed_tools.join(", ") })}</span>}
                </li>
              ))}
            </ul>
          )}
        </section>

        <section>
          <h3 className="list-label list-label-flush">{t("extensions.asksFor")}</h3>
          {items.length === 0 ? (
            <p className="muted">{t("extensions.nothingInstructions")}</p>
          ) : (
            <>
              <p className="muted">{t("extensions.tickOnly")}</p>
              {items.map((i) => (
                <label key={i.key} className="check-row">
                  <input
                    type="checkbox"
                    checked={chosen.has(i.key)}
                    disabled={!pending || busy}
                    onChange={(e) => {
                      const next = new Set(chosen);
                      if (e.target.checked) next.add(i.key);
                      else next.delete(i.key);
                      setChosen(next);
                    }}
                  />
                  <span className="selectable">{i.label}</span>
                </label>
              ))}
              {pending && refused.length > 0 && <p className="tone-warn">{t("extensions.refused", { skills: refused.join(", ") })}</p>}
            </>
          )}
        </section>

        <section>
          <h3 className="list-label list-label-flush">{plural("extensions.scanHeading", v.scan.files_scanned)}</h3>
          <p className="faint">{v.scan.notice}</p>
          {v.scan.findings.length === 0 ? (
            <p className="muted">{t("extensions.noFindings")}</p>
          ) : (
            <ul className="plain-list">
              {v.scan.findings.map((f, n) => (
                <li key={n}>
                  <Badge tone={SEVERITY[f.severity].tone}>{SEVERITY[f.severity].label}</Badge> {f.message}
                  {f.file && (
                    <span className="mono faint">
                      {" "}
                      {f.file}
                      {f.line ? `:${f.line}` : ""}
                    </span>
                  )}
                  {f.excerpt && (
                    <>
                      <br />
                      <span className="mono faint selectable">{t("extensions.packageText", { text: f.excerpt })}</span>
                    </>
                  )}
                </li>
              ))}
              {v.scan.truncated && <li className="muted">{t("extensions.moreFindings")}</li>}
            </ul>
          )}
          {pending && review.serious_findings > 0 && (
            <label className="check-row">
              <input type="checkbox" checked={acknowledged} disabled={busy} onChange={(e) => setAcknowledged(e.target.checked)} />
              <span>{plural("extensions.acknowledge", review.serious_findings)}</span>
            </label>
          )}
        </section>

        <details>
          <summary>{t("extensions.filesCount", { count: v.files.length })}</summary>
          <ul className="plain-list mono faint selectable">
            {v.files.map((f) => (
              <li key={f.path}>
                {f.path} · {formatBytes(f.size)}
              </li>
            ))}
          </ul>
        </details>

        {rejecting && (
          <Field label={t("extensions.reason")} optional hint={t("extensions.reasonHint")}>
            {(p) => <input className="input" value={reason} onChange={(e) => setReason(e.target.value)} {...p} />}
          </Field>
        )}
        {approve.error && <ErrorState compact error={approve.error} title={t("extensions.installFailed")} />}
        {reject.error && <ErrorState compact error={reject.error} title={t("extensions.rejectFailed")} />}
      </div>
    </Dialog>
  );
}
