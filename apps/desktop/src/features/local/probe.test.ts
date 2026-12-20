import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ProbeCheck, ProbeReport } from "@/lib/api-model-probe";
import { contextText, isLoopbackUrl, latestByModel, notRunText, probeHeadline, probeTone, speedText } from "./probe";
import { ProbeCell } from "./ProbeCell";

const ok: ProbeCheck = { verdict: "passed", detail: "fine" };
const bad: ProbeCheck = { verdict: "failed", detail: "answered in text" };
const none: ProbeCheck = { verdict: "error", detail: "no answer within 120 s" };

const report = (over: Partial<ProbeReport> = {}): ProbeReport => ({
  id: 1,
  account_id: "acc",
  provider: "ollama",
  model_id: "qwen3:8b",
  tools: ok,
  structured_output: ok,
  context: { outcome: ok, bound: 8192, passed_tokens: 7400, failed_at: null },
  speed: { outcome: ok, tokens_per_sec: 23.46, output_tokens: 190, elapsed_ms: 8100 },
  started_at: "2026-12-19T09:00:00Z",
  finished_at: "2026-12-19T09:00:30Z",
  ...over,
});
const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");

describe("local model probe logic", () => {
  it("accepts only loopback addresses", () => {
    for (const u of ["http://127.0.0.1:11434", "http://localhost:1234/v1", "http://[::1]:8080/v1", "https://127.5.0.1/x"]) expect(isLoopbackUrl(u), u).toBe(true);
    for (const u of ["http://192.168.1.2:11434", "https://api.openai.com/v1", "file:///127.0.0.1", "nonsense", null, undefined, "http://127.0.0.1.evil.test/"]) expect(isLoopbackUrl(u), String(u)).toBe(false);
  });

  it("keeps the newest report per model", () => {
    const latest = latestByModel([report({ id: 3 }), report({ id: 5 }), report({ id: 4, model_id: "other" })]);
    expect(latest.get("acc/qwen3:8b")?.id).toBe(5);
    expect(latest.get("acc/other")?.id).toBe(4);
  });

  it("reads a failed tool check as the model's limit, and no answer as unknown", () => {
    expect(probeTone(report())).toBe("ok");
    expect(probeHeadline(report())).toBe("Every check passed");
    expect(probeTone(report({ tools: bad }))).toBe("danger");
    expect(probeHeadline(report({ tools: bad }))).toBe("Cannot use tools");
    expect(probeTone(report({ structured_output: bad }))).toBe("warn");
    expect(probeTone(report({ tools: none }))).toBe("neutral");
    expect(probeHeadline(report({ tools: none }))).toBe("Not every check got an answer");
  });

  it("describes context and speed", () => {
    expect(contextText(report())).toBe("recalled up to 8,192 tokens");
    expect(contextText(report({ context: { outcome: bad, bound: 8192, passed_tokens: 2048, failed_at: 4096 } }))).toBe("2,048 tokens (lost at 4,096)");
    expect(contextText(report({ context: { outcome: bad, bound: 8192, passed_tokens: null, failed_at: 1024 } }))).toBe("lost at 1,024 tokens");
    expect(speedText(report())).toBe("23.5 tokens/s");
    expect(speedText(report({ speed: { outcome: none, tokens_per_sec: null, output_tokens: null, elapsed_ms: 10 } }))).toBe("speed unknown");
  });

  it("explains why a cloud model is not probed", () => {
    expect(notRunText({ status: "not_run", refusal: { reason: "cloud_model", provider: "open_ai" }, message: "" })).toContain("cost money");
    expect(notRunText({ status: "not_run", refusal: { reason: "not_loopback", base_url: "http://10.0.0.2:11434" }, message: "" })).toContain("http://10.0.0.2:11434");
  });

  it("renders the probe column", () => {
    const never = text(renderToStaticMarkup(createElement(ProbeCell, { report: undefined, notRun: null, busy: false, onRun: () => {} })));
    expect(never).toContain("Not probed yet");
    expect(never).toContain("Run probe");
    const failed = text(renderToStaticMarkup(createElement(ProbeCell, { report: report({ tools: bad }), notRun: null, busy: false, onRun: () => {} })));
    expect(failed).toContain("Cannot use tools");
    expect(failed).toContain("Tools: failed");
    expect(failed).toContain("JSON: passed");
    const refused = text(renderToStaticMarkup(createElement(ProbeCell, { report: undefined, notRun: "Not run: cloud", busy: false, onRun: () => {} })));
    expect(refused).toContain("Not run: cloud");
  });
});
