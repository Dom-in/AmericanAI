import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Badge, Button, ErrorState, Field, Status } from "@/components/ui";
import { extensionsApi, type SkillReview } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { SEVERITY, VERSION_STATE, formatBytes, grantFrom, permissionItems, skillsRefusedFor } from "@/lib/extensions";
import { toast } from "@/lib/toast";

/**
 * The owner's decision on one package version: what it contains, what the
 * scan found, what it asks for. Approval grants only the boxes ticked and is
 * bound to the content shown (its hash).
 */
export function SkillReviewDialog({ review, onClose }: { review: SkillReview | null; onClose: () => void }) {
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
    onSuccess: (pkg) => done(`${pkg.name} installed`),
  });
  const reject = useMutation({
    mutationFn: (r: SkillReview) => extensionsApi.skillReject(r.package.id, r.version.version, reason),
    onSuccess: () => done("Package rejected; its files were deleted"),
  });
  if (!review) return null;

  const v = review.version;
  const pending = v.state === "pending_review";
  const items = permissionItems(v.requested);
  const granted = grantFrom(v.requested, chosen);
  const refused = skillsRefusedFor(review.skills, granted.tools);
  const totalSize = v.files.reduce((n, f) => n + f.size, 0);
  const state = VERSION_STATE[v.state];
  const busy = approve.isPending || reject.isPending;

  return (
    <Dialog
      open
      onClose={onClose}
      size="lg"
      title={`Review ${v.manifest.name} ${v.version}`}
      description="Everything below except the scan comes from the package and is unverified."
      footer={
        pending ? (
          rejecting ? (
            <>
              <Button variant="ghost" onClick={() => setRejecting(false)} disabled={busy}>
                Back
              </Button>
              <Button variant="danger" busy={reject.isPending} onClick={() => reject.mutate(review)}>
                Reject and delete files
              </Button>
            </>
          ) : (
            <>
              <Button variant="ghost" onClick={() => setRejecting(true)} disabled={busy}>
                Reject
              </Button>
              <Button variant="primary" busy={approve.isPending} disabled={busy || (review.serious_findings > 0 && !acknowledged)} onClick={() => approve.mutate(review)}>
                Approve and install
              </Button>
            </>
          )
        ) : (
          <Button onClick={onClose}>Close</Button>
        )
      }
    >
      <div className="form">
        <dl className="dl">
          <dt>State</dt>
          <dd>
            <Status tone={state.tone}>{state.label}</Status>
            {v.state_reason && <span className="muted"> · {v.state_reason}</span>}
          </dd>
          <dt>Publisher</dt>
          <dd>
            {review.publisher.status === "verified" ? (
              <Badge tone="ok">Verified: {review.publisher.publisher}</Badge>
            ) : (
              <>
                {v.manifest.publisher || "Not stated"} <Badge tone="warn">Unverified</Badge> <span className="faint">{review.publisher.reason}</span>
              </>
            )}
          </dd>
          <dt>Package</dt>
          <dd className="mono selectable">
            {v.package_id} {v.version}
            {v.inferred && <span className="faint"> (a bare skill folder; details inferred)</span>}
          </dd>
          <dt>Description</dt>
          <dd className="selectable">{v.manifest.description || "None"}</dd>
          <dt>Licence</dt>
          <dd>{v.manifest.license || "Not stated"}</dd>
          <dt>Copied from</dt>
          <dd className="mono selectable">{v.origin}</dd>
          <dt>Content</dt>
          <dd>
            {v.files.length} files, {formatBytes(totalSize)} <span className="mono faint selectable">sha256 {v.content_hash.slice(0, 16)}…</span>
          </dd>
        </dl>

        {v.diff && (
          <section>
            <h3 className="list-label list-label-flush">Changes from {v.diff.from_version}</h3>
            <p className="selectable">{v.diff.summary}</p>
            {v.diff.downgrade && <p className="tone-warn">This is an older version than the one installed.</p>}
            {permissionItems(v.diff.permissions_added).length > 0 && <p className="tone-warn">Newly asks for: {permissionItems(v.diff.permissions_added).map((i) => i.label).join("; ")}.</p>}
          </section>
        )}

        <section>
          <h3 className="list-label list-label-flush">Skills ({review.skills.length})</h3>
          {review.skills.length === 0 ? (
            <p className="muted">No skills. The package may only carry templates, which this version does not use.</p>
          ) : (
            <ul className="plain-list">
              {review.skills.map((s) => (
                <li key={s.skill.name}>
                  <strong>{s.skill.name}</strong> <span className="muted selectable">{s.description}</span>
                  {s.allowed_tools.length > 0 && <span className="faint"> · names tools: {s.allowed_tools.join(", ")}</span>}
                </li>
              ))}
            </ul>
          )}
        </section>

        <section>
          <h3 className="list-label list-label-flush">What it asks for</h3>
          {items.length === 0 ? (
            <p className="muted">Nothing: instructions only.</p>
          ) : (
            <>
              <p className="muted">Tick only what you want to give. A skill gives no tool to anyone: an employee can use a named tool only if they already hold it. In this version network, file and script grants are recorded but nothing uses them, and a skill's scripts are never run.</p>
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
              {pending && refused.length > 0 && <p className="tone-warn">Without the tools they name, employees will be refused these skills: {refused.join(", ")}.</p>}
            </>
          )}
        </section>

        <section>
          <h3 className="list-label list-label-flush">Scan ({v.scan.files_scanned} files read, nothing run)</h3>
          <p className="faint">{v.scan.notice}</p>
          {v.scan.findings.length === 0 ? (
            <p className="muted">No findings. That does not mean the package is safe.</p>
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
                      <span className="mono faint selectable">Package text: {f.excerpt}</span>
                    </>
                  )}
                </li>
              ))}
              {v.scan.truncated && <li className="muted">More findings were left out.</li>}
            </ul>
          )}
          {pending && review.serious_findings > 0 && (
            <label className="check-row">
              <input type="checkbox" checked={acknowledged} disabled={busy} onChange={(e) => setAcknowledged(e.target.checked)} />
              <span>I have read the {review.serious_findings} high or critical findings and still want to install it.</span>
            </label>
          )}
        </section>

        <details>
          <summary>Files ({v.files.length})</summary>
          <ul className="plain-list mono faint selectable">
            {v.files.map((f) => (
              <li key={f.path}>
                {f.path} · {formatBytes(f.size)}
              </li>
            ))}
          </ul>
        </details>

        {rejecting && (
          <Field label="Reason" optional hint="Kept with the package record.">
            {(p) => <input className="input" value={reason} onChange={(e) => setReason(e.target.value)} {...p} />}
          </Field>
        )}
        {approve.error && <ErrorState compact error={approve.error} title="The package was not installed" />}
        {reject.error && <ErrorState compact error={reject.error} title="The package was not rejected" />}
      </div>
    </Dialog>
  );
}
