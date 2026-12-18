import { useQueryClient } from "@tanstack/react-query";
import { Cpu, Info, Plus, Radar } from "lucide-react";
import { useMemo, useState } from "react";
import { Link } from "react-router";
import { CapabilityRow, HealthStatusMark } from "@/components/domain";
import { Button, EmptyState, ErrorState, Page, Panel, Skeleton, Status } from "@/components/ui";
import { api, toAppError, type LocalProbe, type ModelEntry, type ProviderDescriptor } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { failureCopy } from "@/lib/failures";
import { formatBytes, formatContext, formatLatency, formatRelative } from "@/lib/format";
import { useAccounts, useCatalog, useLocalProbes, useModels } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";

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
        toast("success", tt("local.connected", { name: d.name }), tt("local.modelsListed", { count: report.models_found }));
      } catch (e) {
        const err = toAppError(e);
        toast("error", tt("local.addedListFailed", { name: d.name }), `${failureCopy(err.providerKind).title}: ${err.message}`);
      }
    } catch (e) {
      toast("error", tt("local.addFailed", { name: d.name }), toAppError(e).message);
    } finally {
      setAdding(null);
    }
  };

  return (
    <Page
      title={tt("local.title")}
      description={tt("local.description")}
      actions={
        <Button variant="primary" icon={Radar} onClick={detect} busy={probes.isFetching}>
          {tt("local.detect")}
        </Button>
      }
    >
      {probes.error && <ErrorState error={probes.error} title={tt("local.detectFailed")} onRetry={detect} />}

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
                          <Status tone="neutral">{tt("local.probing")}</Status>
                        ) : !probe ? (
                          <Status tone="neutral">{tt("local.notProbed")}</Status>
                        ) : probe.reachable ? (
                          <Status tone="ok">
                            {tt("local.answering", { count: probe.models.length })} · {formatLatency(probe.latency_ms)}
                          </Status>
                        ) : (
                          <Status tone="neutral">{tt("local.notDetected")}</Status>
                        )}
                        {!probes.isFetching && probe && !probe.reachable && probe.error && <small className="selectable">{probe.error}</small>}
                        {!probes.isFetching && probe?.reachable && probe.models.length > 0 && (
                          <small className="truncate selectable" title={probe.models.join(", ")}>
                            {probe.models.slice(0, 3).join(", ")}
                            {probe.models.length > 3 ? ` ${tt("local.andMore", { count: probe.models.length - 3 })}` : ""}
                          </small>
                        )}
                        {!probes.isFetching && probe?.reachable && shared.length > 0 && (
                          <small className="tone-warn">{tt("local.samePort", { names: shared.map(nameOf).join(", ") })}</small>
                        )}
                      </div>
                    </td>
                    <td>
                      {own.length === 0 ? (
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
                      )}
                    </td>
                    <td>
                      <div className="row-actions">
                        {probe?.reachable && probe.existing_account_ids.length === 0 && (
                          <Button size="sm" variant="primary" icon={Plus} onClick={() => void addDetected(d)} busy={adding === d.kind}>
                            {tt("local.add")}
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
          {tt("local.detectionNote")} <Link to="/accounts?add=1">{tt("accounts.title")}</Link>.
        </span>
      </p>

      <Panel title={localModels.length > 0 ? tt("local.localModelsCount", { count: localModels.length }) : tt("local.localModels")} flush>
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
