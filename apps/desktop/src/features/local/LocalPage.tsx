import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Cpu, Info, Plus, Radar } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router";
import { CapabilityRow, HealthStatusMark } from "@/components/domain";
import { Button, EmptyState, ErrorState, Page, Panel, Skeleton, Status } from "@/components/ui";
import { api, toAppError, type ModelEntry, type ProviderAccount, type ProviderDescriptor } from "@/lib/api";
import { localDetectApi, type LocalFinding } from "@/lib/api-local-detect";
import { CONTEXT_BOUNDS, modelProbeApi, PROBE_DEFAULTS } from "@/lib/api-model-probe";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { formatBytes, formatContext, formatRelative } from "@/lib/format";
import { useAccounts, useCatalog, useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";
import { canAdd, findingsFor, findingText, findingTone, otherFindings } from "./detect";
import { isLoopbackUrl, latestByModel, notRunText, probeKey } from "./probe";
import { ProbeCell } from "./ProbeCell";

/** Context bounds offered for the probe; larger ones take longer on slow hardware. */
const PROBE_BOUNDS = [4096, 8192, 16384, 32768].filter((b) => b >= CONTEXT_BOUNDS.min && b <= CONTEXT_BOUNDS.max);
const PROBE_RESULTS_KEY = ["model_probe_results"] as const;

/** Read an optional string field from a provider's free-form model details. */
function detail(details: unknown, key: string): string | null {
  if (typeof details !== "object" || details === null) return null;
  const value = (details as Record<string, unknown>)[key];
  return typeof value === "string" && value.trim() !== "" ? value : null;
}

/** Detection runs only when the owner presses Detect (LOCAL_DETECTION.md rule 10). */
type Detection = { status: "idle" } | { status: "running" } | { status: "done"; findings: LocalFinding[] } | { status: "error"; error: unknown };

/** The detection column of one server row. Exported for tests. */
export function DetectionCell({ detection, findings }: { detection: Detection; findings: LocalFinding[] }) {
  if (detection.status === "running") return <Status tone="neutral">{tt("local.probing")}</Status>;
  if (detection.status !== "done") return <Status tone="neutral">{tt("local.notProbed")}</Status>;
  if (findings.length === 0) return <Status tone="neutral">{tt("local.notDetected")}</Status>;
  return (
    <div className="cell-stack">
      {findings.map((f) => (
        <div key={f.port} className="cell-stack">
          <Status tone={findingTone(f)}>{findingText(f)}</Status>
          <small className="mono selectable">{f.base_url}</small>
          {f.loaded != null && <small>{tt("local.loadedCount", { count: f.loaded })}</small>}
          {f.models.length > 0 && (
            <small className="truncate selectable" title={f.models.join(", ")}>
              {f.models.slice(0, 3).join(", ")}
              {f.models.length > 3 ? ` ${tt("local.andMore", { count: f.models.length - 3 })}` : ""}
            </small>
          )}
          {f.state.state === "needs_key" && (
            <small>
              {tt("local.needsKeyHint")} <Link to="/connections?add=1">{tt("nav.area.connections.label")}</Link>.
            </small>
          )}
        </div>
      ))}
    </div>
  );
}

export function LocalPage() {
  const client = useQueryClient();
  const catalog = useCatalog();
  const accounts = useAccounts();
  const models = useModels();
  const [detection, setDetection] = useState<Detection>({ status: "idle" });
  const [adding, setAdding] = useState<string | null>(null);
  const [addedUrls, setAddedUrls] = useState<ReadonlySet<string>>(new Set());
  const probes = useQuery({ queryKey: PROBE_RESULTS_KEY, queryFn: modelProbeApi.results });
  const [probing, setProbing] = useState<string | null>(null);
  const [notRun, setNotRun] = useState<Record<string, string>>({});
  const [bound, setBound] = useState(PROBE_DEFAULTS.context_bound);

  const servers = useMemo(() => (catalog.data ?? []).filter((d) => d.local && d.protocol !== "mock"), [catalog.data]);
  const localAccounts = (accounts.data ?? []).filter((a) => servers.some((d) => d.kind === a.provider));
  /** Custom OpenAI-compatible accounts on this computer count as local servers too. */
  const loopbackCustom = new Set((accounts.data ?? []).filter((a) => a.provider === "custom" && isLoopbackUrl(a.base_url)).map((a) => a.id));
  const localModels = (models.data ?? []).filter((m) => (m.local || loopbackCustom.has(m.account_id)) && m.provider !== "mock");
  const latestProbe = useMemo(() => latestByModel(probes.data ?? []), [probes.data]);

  /** Run the probe for one model. The backend refuses anything not on this computer. */
  const runProbe = async (m: ModelEntry) => {
    const key = probeKey(m.account_id, m.info.model_id);
    setProbing(key);
    setNotRun(({ [key]: _gone, ...rest }) => rest);
    try {
      const run = await modelProbeApi.run(m.account_id, m.info.model_id, { ...PROBE_DEFAULTS, context_bound: bound });
      if (run.status === "not_run") {
        setNotRun((n) => ({ ...n, [key]: notRunText(run) }));
      } else {
        void client.invalidateQueries({ queryKey: PROBE_RESULTS_KEY });
        toast("success", tt("localProbe.done", { model: m.info.model_id }));
      }
    } catch (e) {
      toast("error", tt("localProbe.failed", { model: m.info.model_id }), toAppError(e).message);
    } finally {
      setProbing(null);
    }
  };
  const findings = detection.status === "done" ? detection.findings : [];
  const others = otherFindings(servers, findings);
  const nameOf = (kind: string) => (catalog.data ?? []).find((d) => d.kind === kind)?.name ?? kind;

  const detect = async () => {
    setDetection({ status: "running" });
    try {
      setDetection({ status: "done", findings: await localDetectApi.detect() });
    } catch (error) {
      setDetection({ status: "error", error });
    }
  };

  /** Create an account at a detected server's address and list its models. */
  const addFinding = async (f: LocalFinding) => {
    if (!f.provider) return;
    const name = f.provider === "custom" ? tt("local.customName", { port: f.port }) : nameOf(f.provider);
    setAdding(f.base_url);
    try {
      const account = await api.accountAdd({ provider: f.provider, display_name: name, base_url: f.base_url });
      setAddedUrls((s) => new Set(s).add(f.base_url));
      void client.invalidateQueries({ queryKey: queryKeys.accounts });
      try {
        const report = await api.modelsDiscover(account.id);
        toast("success", tt("local.connected", { name }), tt("local.modelsListed", { count: report.models_found }));
      } catch (e) {
        const err = toAppError(e);
        toast("error", tt("local.addedListFailed", { name }), `${failureCopy(err.providerKind).title}: ${err.message}`);
      }
    } catch (e) {
      toast("error", tt("local.addFailed", { name }), toAppError(e).message);
    } finally {
      setAdding(null);
    }
  };

  const addButtons = (list: LocalFinding[]) =>
    list
      .filter((f) => canAdd(f, addedUrls))
      .map((f) => (
        <Button key={f.port} size="sm" variant="primary" icon={Plus} onClick={() => void addFinding(f)} busy={adding === f.base_url}>
          {list.length > 1 ? tt("local.addPort", { port: f.port }) : tt("local.add")}
        </Button>
      ));

  const ownAccounts = (own: ProviderAccount[]) =>
    own.length === 0 ? (
      <span className="faint">{tt("local.notAdded")}</span>
    ) : (
      <div className="cell-stack">
        {own.map((a) => (
          <span key={a.id} className="local-account">
            <span className="truncate">{a.display_name}</span>
            <HealthStatusMark account={a} />
          </span>
        ))}
      </div>
    );

  return (
    <Page
      title={tt("local.title")}
      description={tt("local.description")}
      actions={
        <Button variant="primary" icon={Radar} onClick={() => void detect()} busy={detection.status === "running"}>
          {tt("local.detect")}
        </Button>
      }
    >
      {detection.status === "error" && <ErrorState error={detection.error} title={tt("local.detectFailed")} onRetry={() => void detect()} />}

      <Panel title={tt("local.servers")} flush>
        {catalog.isPending ? (
          <Skeleton lines={5} />
        ) : (
          <table aria-label={tt("local.localServers")} className="table local-table">
            <thead>
              <tr>
                <th scope="col">{tt("local.server")}</th>
                <th scope="col">{tt("local.defaultAddress")}</th>
                <th scope="col">{tt("local.detection")}</th>
                <th scope="col">{tt("accounts.col.account")}</th>
                <th scope="col">
                  <span className="sr-only">{tt("backups.col.actions")}</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {servers.map((d: ProviderDescriptor) => {
                const mine = findingsFor(d, findings);
                return (
                  <tr key={d.kind}>
                    <td>
                      <div className="cell-stack">
                        <span>{d.name}</span>
                        <small>{d.notes}</small>
                      </div>
                    </td>
                    <td>
                      <span className="mono selectable">{d.default_base_url}</span>
                    </td>
                    <td>
                      <DetectionCell detection={detection} findings={mine} />
                    </td>
                    <td>{ownAccounts(localAccounts.filter((a) => a.provider === d.kind))}</td>
                    <td>
                      <div className="row-actions">{addButtons(mine)}</div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </Panel>
      {others.length > 0 && (
        <Panel title={tt("local.otherServers")} flush>
          <table aria-label={tt("local.otherServers")} className="table local-table">
            <thead>
              <tr>
                <th scope="col">{tt("local.port")}</th>
                <th scope="col">{tt("local.detection")}</th>
                <th scope="col">
                  <span className="sr-only">{tt("backups.col.actions")}</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {others.map((f) => (
                <tr key={f.port}>
                  <td>
                    <span className="mono">{f.port}</span>
                  </td>
                  <td>
                    <DetectionCell detection={detection} findings={[f]} />
                  </td>
                  <td>
                    <div className="row-actions">{addButtons([f])}</div>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </Panel>
      )}
      <p className="note">
        <Info size={13} aria-hidden />
        <span>
          {tt("local.detectionNote")} <Link to="/connections?add=1">{tt("nav.area.connections.label")}</Link>.
        </span>
      </p>

      <Panel
        title={localModels.length > 0 ? tt("local.localModelsCount", { count: localModels.length }) : tt("local.localModels")}
        flush
        actions={
          localModels.length > 0 && (
            <select className="select" aria-label={tt("localProbe.bound")} title={tt("localProbe.bound")} value={bound} onChange={(e) => setBound(Number(e.target.value))}>
              {PROBE_BOUNDS.map((b) => (
                <option key={b} value={b}>
                  {tt("localProbe.boundOption", { value: formatContext(b) })}
                </option>
              ))}
            </select>
          )
        }
      >
        {models.isPending ? (
          <Skeleton />
        ) : models.error ? (
          <ErrorState compact error={models.error} onRetry={() => void models.refetch()} />
        ) : localModels.length === 0 ? (
          <EmptyState compact icon={Cpu} title={tt("local.noModels")}>
            <p>{localAccounts.length === 0 ? tt("local.noModelsAdd") : tt("local.noModelsPull")}</p>
          </EmptyState>
        ) : (
          <div className="table-wrap">
            <table aria-label={tt("local.localModels")} className="table">
              <thead>
                <tr>
                  <th scope="col">{tt("local.model")}</th>
                  <th scope="col">{tt("local.server")}</th>
                  <th scope="col" className="col-num">{tt("local.sizeOnDisk")}</th>
                  <th scope="col">{tt("local.parameters")}</th>
                  <th scope="col">{tt("local.quantisation")}</th>
                  <th scope="col" className="col-num">{tt("local.context")}</th>
                  <th scope="col">{tt("local.capabilities")}</th>
                  <th scope="col">{tt("local.lastVerified")}</th>
                  <th scope="col">{tt("localProbe.column")}</th>
                </tr>
              </thead>
              <tbody>
                {localModels.map((m: ModelEntry) => (
                  <tr key={`${m.account_id}/${m.info.model_id}`} className={m.available ? undefined : "is-dim"}>
                    <td>
                      <div className="cell-stack">
                        <span className="mono truncate selectable">{m.info.model_id}</span>
                        {!m.available && <small>{tt("local.noLongerListed")}</small>}
                      </div>
                    </td>
                    <td>
                      <div className="cell-stack">
                        <span className="truncate">{m.account_name}</span>
                        <small>{m.provider_name}</small>
                      </div>
                    </td>
                    <td className="col-num">{m.info.size_bytes == null ? <span className="faint">{tt("local.notReported")}</span> : formatBytes(m.info.size_bytes)}</td>
                    <td>{detail(m.info.details, "parameter_size") ?? <span className="faint">{tt("local.notReported")}</span>}</td>
                    <td>{detail(m.info.details, "quantization_level") ?? <span className="faint">{tt("local.notReported")}</span>}</td>
                    <td className="col-num">{m.info.context_window == null ? <span className="faint">{tt("common.unknown")}</span> : formatContext(m.info.context_window)}</td>
                    <td>
                      <CapabilityRow capabilities={m.info.capabilities} only={["tools", "vision", "embeddings"]} />
                    </td>
                    <td>{m.last_verified_at ? formatRelative(m.last_verified_at) : <span className="faint">{tt("local.neverUsed")}</span>}</td>
                    <td>
                      <ProbeCell
                        report={latestProbe.get(probeKey(m.account_id, m.info.model_id))}
                        notRun={notRun[probeKey(m.account_id, m.info.model_id)] ?? null}
                        busy={probing === probeKey(m.account_id, m.info.model_id)}
                        onRun={() => void runProbe(m)}
                      />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
      <p className="note">
        <Info size={13} aria-hidden />
        <span>{tt("localProbe.note")}</span>
      </p>
    </Page>
  );
}
