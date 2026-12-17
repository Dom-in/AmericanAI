import { useQueryClient } from "@tanstack/react-query";
import { Cpu, Info, Plus, Radar } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router";
import { CapabilityRow, HealthStatusMark } from "@/components/domain";
import { Button, EmptyState, ErrorState, Page, Panel, Skeleton, Status } from "@/components/ui";
import { api, toAppError, type LocalProbe, type ModelEntry, type ProviderDescriptor } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { formatBytes, formatContext, formatLatency, formatRelative, plural } from "@/lib/format";
import { useAccounts, useCatalog, useLocalProbes, useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";

/** Read an optional string field from a provider's free-form model details. */
function detail(details: unknown, key: string): string | null {
  if (typeof details !== "object" || details === null) return null;
  const value = (details as Record<string, unknown>)[key];
  return typeof value === "string" && value.trim() !== "" ? value : null;
}

export function LocalPage() {
  const client = useQueryClient();
  const catalog = useCatalog();
  const accounts = useAccounts();
  const models = useModels();
  const probes = useLocalProbes();
  const [adding, setAdding] = useState<string | null>(null);

  const servers = useMemo(() => (catalog.data ?? []).filter((d) => d.local && d.protocol !== "mock"), [catalog.data]);
  const localAccounts = (accounts.data ?? []).filter((a) => servers.some((d) => d.kind === a.provider));
  const localModels = (models.data ?? []).filter((m) => m.local && m.provider !== "mock");
  const probeOf = (d: ProviderDescriptor): LocalProbe | undefined => probes.data?.find((p) => p.provider === d.kind);
  const nameOf = (kind: string) => servers.find((d) => d.kind === kind)?.name ?? kind;

  const detect = () => void client.invalidateQueries({ queryKey: queryKeys.localProbes });

  /** Create an account for a detected server and list its models. */
  const addDetected = async (d: ProviderDescriptor) => {
    setAdding(d.kind);
    try {
      const account = await api.accountAdd({ provider: d.kind, display_name: d.name });
      try {
        const report = await api.modelsDiscover(account.id);
        toast("success", `${d.name} connected`, `${plural(report.models_found, "model")} listed.`);
      } catch (e) {
        const err = toAppError(e);
        toast("error", `${d.name} was added, but listing its models failed`, `${failureCopy(err.providerKind).title}: ${err.message}`);
      }
    } catch (e) {
      toast("error", `Could not add ${d.name}`, toAppError(e).message);
    } finally {
      setAdding(null);
    }
  };

  return (
    <Page
      title="Local AI"
      description="Model servers running on this machine. Requests to them never leave it and carry no per-token charge."
      actions={
        <Button variant="primary" icon={Radar} onClick={detect} busy={probes.isFetching}>
          Detect on default ports
        </Button>
      }
    >
      {probes.error && <ErrorState error={probes.error} title="Detection failed" onRetry={detect} />}

      <Panel title="Servers" flush>
        {catalog.isPending ? (
          <Skeleton lines={5} />
        ) : (
          <table className="table local-table">
            <thead>
              <tr>
                <th>Server</th>
                <th>Default address</th>
                <th>Detection</th>
                <th>Account</th>
                <th>
                  <span className="sr-only">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {servers.map((d) => {
                const probe = probeOf(d);
                const own = localAccounts.filter((a) => a.provider === d.kind);
                const shared = probe?.shares_default_url_with ?? [];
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
                      <div className="cell-stack">
                        {probes.isFetching ? (
                          <Status tone="neutral">Probing…</Status>
                        ) : !probe ? (
                          <Status tone="neutral">Not probed</Status>
                        ) : probe.reachable ? (
                          <Status tone="ok">
                            Answering, {plural(probe.models.length, "model")} · {formatLatency(probe.latency_ms)}
                          </Status>
                        ) : (
                          <Status tone="neutral">Not detected</Status>
                        )}
                        {!probes.isFetching && probe && !probe.reachable && probe.error && <small className="selectable">{probe.error}</small>}
                        {!probes.isFetching && probe?.reachable && probe.models.length > 0 && (
                          <small className="truncate selectable" title={probe.models.join(", ")}>
                            {probe.models.slice(0, 3).join(", ")}
                            {probe.models.length > 3 ? ` and ${probe.models.length - 3} more` : ""}
                          </small>
                        )}
                        {!probes.isFetching && probe?.reachable && shared.length > 0 && (
                          <small className="tone-warn">Same port as {shared.map(nameOf).join(", ")}: the answer cannot tell which one is running.</small>
                        )}
                      </div>
                    </td>
                    <td>
                      {own.length === 0 ? (
                        <span className="faint">not added</span>
                      ) : (
                        <div className="cell-stack">
                          {own.map((a) => (
                            <span key={a.id} className="local-account">
                              <span className="truncate">{a.display_name}</span>
                              <HealthStatusMark account={a} />
                            </span>
                          ))}
                        </div>
                      )}
                    </td>
                    <td>
                      <div className="row-actions">
                        {probe?.reachable && probe.existing_account_ids.length === 0 && (
                          <Button size="sm" variant="primary" icon={Plus} onClick={() => void addDetected(d)} busy={adding === d.kind}>
                            Add
                          </Button>
                        )}
                      </div>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </Panel>
      <p className="note">
        <Info size={13} aria-hidden />
        <span>
          Detection sends one request to each server's model listing at its default address and changes nothing. A server on another port or machine can be added by hand in <Link to="/accounts?add=1">AI Accounts</Link>.
        </span>
      </p>

      <Panel title={`Local models${localModels.length > 0 ? ` (${localModels.length})` : ""}`} flush>
        {models.isPending ? (
          <Skeleton />
        ) : models.error ? (
          <ErrorState compact error={models.error} onRetry={() => void models.refetch()} />
        ) : localModels.length === 0 ? (
          <EmptyState compact icon={Cpu} title="No local models registered">
            <p>{localAccounts.length === 0 ? "Add a detected server above and its models are listed here with their size on disk." : "The local accounts list no models. Pull or load a model in the server, then test the account's connection in AI Accounts."}</p>
          </EmptyState>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Model</th>
                  <th>Server</th>
                  <th className="col-num">Size on disk</th>
                  <th>Parameters</th>
                  <th>Quantisation</th>
                  <th className="col-num">Context</th>
                  <th>Capabilities</th>
                  <th>Last verified</th>
                </tr>
              </thead>
              <tbody>
                {localModels.map((m: ModelEntry) => (
                  <tr key={`${m.account_id}/${m.info.model_id}`} className={m.available ? undefined : "is-dim"}>
                    <td>
                      <div className="cell-stack">
                        <span className="mono truncate selectable">{m.info.model_id}</span>
                        {!m.available && <small>no longer listed by the server</small>}
                      </div>
                    </td>
                    <td>
                      <div className="cell-stack">
                        <span className="truncate">{m.account_name}</span>
                        <small>{m.provider_name}</small>
                      </div>
                    </td>
                    <td className="col-num">{m.info.size_bytes == null ? <span className="faint">not reported</span> : formatBytes(m.info.size_bytes)}</td>
                    <td>{detail(m.info.details, "parameter_size") ?? <span className="faint">not reported</span>}</td>
                    <td>{detail(m.info.details, "quantization_level") ?? <span className="faint">not reported</span>}</td>
                    <td className="col-num">{m.info.context_window == null ? <span className="faint">unknown</span> : formatContext(m.info.context_window)}</td>
                    <td>
                      <CapabilityRow capabilities={m.info.capabilities} only={["tools", "vision", "embeddings"]} />
                    </td>
                    <td>{m.last_verified_at ? formatRelative(m.last_verified_at) : <span className="faint">never used</span>}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Panel>
    </Page>
  );
}
