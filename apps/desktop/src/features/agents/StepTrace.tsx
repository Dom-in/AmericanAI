import type { CliLaunchUsage, CliModelTokens, RunDetail } from "@/lib/api";
import { Panel } from "@/components/ui";
import { formatInt, formatLatency, formatRelative, formatUsd } from "@/lib/format";
import { plural, t } from "@/lib/i18n";
import { runTotals, type StepNumbers } from "@/lib/run-trace";
import { WorkLine } from "./WorkLine";

const na = () => t("runTrace.notAvailable");
const tokens = (n: number | null) => (n == null ? na() : formatInt(n));
const time = (ms: number | null) => (ms == null ? na() : formatLatency(ms));

/** A step as one line, "Step 3" with its numbers; expands to every recorded value and request. */
export function StepTraceRow({ numbers }: { numbers: StepNumbers | undefined }) {
  if (!numbers) return null;
  const s = numbers;
  const line = [
    t("runTrace.step", { step: s.step }),
    // No recorded request (an external CLI's step): the opened line says what is not available.
    s.requests.length > 0 ? t("runTrace.inOut", { input: tokens(s.input), output: tokens(s.output) }) : null,
    s.modelMs != null ? t("runTrace.modelTime", { time: formatLatency(s.modelMs) }) : null,
    s.toolMs != null ? t("runTrace.toolTime", { time: formatLatency(s.toolMs) }) : null,
    s.cost != null ? formatUsd(s.cost) : null,
    s.failed > 0 ? plural("runTrace.failed", s.failed) : null,
  ].filter(Boolean);
  return (
    <WorkLine
      className="step-line"
      body={
        <>
          <dl className="step-trace-grid">
            <dt>{t("runTrace.input")}</dt>
            <dd className="num">{tokens(s.input)}</dd>
            <dt>{t("runTrace.output")}</dt>
            <dd className="num">{tokens(s.output)}</dd>
            <dt>{t("runTrace.cacheRead")}</dt>
            <dd className="num">{tokens(s.cacheRead)}</dd>
            <dt>{t("runTrace.cacheWrite")}</dt>
            <dd className="num">{tokens(s.cacheWrite)}</dd>
            <dt>{t("runTrace.modelTimeLabel")}</dt>
            <dd className="num">{time(s.modelMs)}</dd>
            <dt>{t("runTrace.toolTimeLabel")}</dt>
            <dd className="num">{time(s.toolMs)}</dd>
            <dt>{t("runTrace.cost")}</dt>
            <dd>
              <span className="num">{s.cost == null ? na() : formatUsd(s.cost)}</span>
              {s.unpriced > 0 && <span className="faint"> · {plural("runTrace.unpriced", s.unpriced)}</span>}
            </dd>
          </dl>
          {s.requests.length > 0 && (
            <ul className="plain-list step-trace-requests">
              {s.requests.map((r, i) => (
                <li key={i} className={r.success ? "faint" : "tone-danger"}>
                  <span className="mono">{r.model_id}</span> · {formatLatency(r.latency_ms)}
                  {!r.success && <> · {t("runTrace.requestFailed", { kind: r.error_kind ?? na() })}</>}
                </li>
              ))}
            </ul>
          )}
        </>
      }
    >
      <span className="num">{line.join(" · ")}</span>
    </WorkLine>
  );
}

/** Run totals over every recorded request, plus what external CLI launches reported. */
export function RunTraceSummary({ detail, steps }: { detail: Pick<RunDetail, "trace">; steps: Map<number, StepNumbers> }) {
  const launches = detail.trace.cli_launches;
  const tot = runTotals(steps.values());
  if (tot.requests === 0 && launches.length === 0) return null;
  const cost =
    tot.knownCost == null ? na() : tot.unpriced > 0 ? t("runTrace.atLeast", { amount: formatUsd(tot.knownCost) }) : formatUsd(tot.knownCost);
  return (
    <Panel title={t("runTrace.title")} className="run-numbers">
      <div className="stack">
        {tot.requests > 0 && (
          <dl className="step-trace-grid">
            <dt>{t("runTrace.requests")}</dt>
            <dd className="num">
              {formatInt(tot.requests)}
              {tot.failed > 0 && <span className="faint"> · {plural("runTrace.failed", tot.failed)}</span>}
            </dd>
            <dt>{t("runTrace.input")}</dt>
            <dd className="num">{tokens(tot.input)}</dd>
            <dt>{t("runTrace.output")}</dt>
            <dd className="num">{tokens(tot.output)}</dd>
            <dt>{t("runTrace.cacheRead")}</dt>
            <dd className="num">{tokens(tot.cacheRead)}</dd>
            <dt>{t("runTrace.cacheWrite")}</dt>
            <dd className="num">{tokens(tot.cacheWrite)}</dd>
            <dt>{t("runTrace.modelTimeLabel")}</dt>
            <dd className="num">{time(tot.modelMs)}</dd>
            <dt>{t("runTrace.toolTimeLabel")}</dt>
            <dd className="num">{time(tot.toolMs)}</dd>
            <dt>{t("runTrace.cost")}</dt>
            <dd>
              <span className="num">{cost}</span>
              {tot.unpriced > 0 && <span className="faint"> · {plural("runTrace.unpriced", tot.unpriced)}</span>}
            </dd>
          </dl>
        )}
        {launches.length > 0 && <CliLaunches launches={launches} />}
      </div>
    </Panel>
  );
}

/** What each model of a launch used, when there was more than one. */
function ModelTokens({ models }: { models: CliModelTokens[] }) {
  return (
    <ul className="plain-list step-trace-requests" aria-label={t("runTrace.perModel")}>
      {models.map((m) => (
        <li key={m.model} className="faint">
          <span className="mono">{m.model}</span> · <span className="num">{t("runTrace.inOut", { input: tokens(m.input_tokens), output: tokens(m.output_tokens) })}</span>
          {m.cache_read_tokens != null && <> · {t("runTrace.cacheRead")}: <span className="num">{formatInt(m.cache_read_tokens)}</span></>}
          {m.cache_write_tokens != null && <> · {t("runTrace.cacheWrite")}: <span className="num">{formatInt(m.cache_write_tokens)}</span></>}
        </li>
      ))}
    </ul>
  );
}

function CliLaunches({ launches }: { launches: CliLaunchUsage[] }) {
  return (
    <div className="stack">
      <h3 className="step-trace-heading">{t("runTrace.cliTitle")}</h3>
      <p className="faint">{t("runTrace.cliNote")}</p>
      <ul className="plain-list">
        {launches.map((l, i) => (
          <li key={i} className="stack">
            <strong>{t("runTrace.cliLaunch", { agent: l.agent_id, when: formatRelative(l.at) })}</strong>
            <dl className="step-trace-grid">
              <dt>{t("runTrace.model")}</dt>
              <dd className="mono">{l.model_id ?? (l.models.map((m) => m.model).join(", ") || na())}</dd>
              <dt>{t("runTrace.input")}</dt>
              <dd className="num">{tokens(l.input_tokens)}</dd>
              <dt>{t("runTrace.output")}</dt>
              <dd className="num">{tokens(l.output_tokens)}</dd>
              <dt>{t("runTrace.cacheRead")}</dt>
              <dd className="num">{tokens(l.cache_read_tokens)}</dd>
              <dt>{t("runTrace.cacheWrite")}</dt>
              <dd className="num">{tokens(l.cache_write_tokens)}</dd>
              <dt>{t("runTrace.wallTime")}</dt>
              <dd className="num">{formatLatency(l.duration_ms)}</dd>
              <dt>{t("runTrace.apiPrice")}</dt>
              <dd>{l.api_list_price_usd == null ? na() : t("runTrace.apiEstimate", { amount: formatUsd(l.api_list_price_usd) })}</dd>
              {l.cli_estimate_usd != null && (
                <>
                  <dt>{t("runTrace.ownEstimate")}</dt>
                  <dd>
                    {t("runTrace.ownEstimateValue", { amount: formatUsd(l.cli_estimate_usd) })}
                    <div className="faint">{t("runTrace.ownEstimateNote")}</div>
                  </dd>
                </>
              )}
            </dl>
            {l.models.length > 1 && <ModelTokens models={l.models} />}
          </li>
        ))}
      </ul>
    </div>
  );
}
