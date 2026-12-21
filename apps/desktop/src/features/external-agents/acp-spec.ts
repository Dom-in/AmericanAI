/**
 * The saved settings for an agent that speaks the open Agent Client Protocol,
 * from the few things the owner types. The backend checks all of it again on
 * save and before every launch.
 */
import type { ExtAgentSpec } from "@/lib/api-ext-agents";
import type { Role } from "@/lib/api-session";

/** Only the owner or an admin may add, switch or remove an agent (the backend checks it too). */
export function mayManageAgents(role: Role | null | undefined): boolean {
  return role === "owner" || role === "admin";
}

export interface AcpAgentInput {
  name: string;
  program: string;
  /** Start arguments as typed; see `splitArguments`. */
  startArguments: string;
}

/** Words separated by spaces; double quotes keep spaces together. Null when a quote is left open. */
export function splitArguments(text: string): string[] | null {
  const out: string[] = [];
  let word: string | null = null;
  let quoted = false;
  for (const c of text) {
    if (c === '"') {
      quoted = !quoted;
      word ??= "";
    } else if (!quoted && /\s/.test(c)) {
      if (word !== null) out.push(word);
      word = null;
    } else {
      word = (word ?? "") + c;
    }
  }
  if (quoted) return null;
  if (word !== null) out.push(word);
  return out;
}

/** A bare program name or a full path; a relative path would depend on the working folder. */
export function programOk(program: string): boolean {
  const p = program.trim();
  if (!p) return false;
  return !/[\\/:]/.test(p) || /^[A-Za-z]:[\\/]/.test(p) || p.startsWith("/") || p.startsWith("\\\\");
}

/** An id from the name that no listed agent has: saving under a taken id would replace that agent. */
export function acpAgentId(name: string, taken: readonly string[]): string {
  const slug = name
    .normalize("NFKD")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 40)
    .replace(/-+$/, "");
  const base = slug ? `acp-${slug}` : "acp-agent";
  let id = base;
  for (let n = 2; taken.includes(id); n++) id = `${base}-${n}`;
  return id;
}

export function acpAgentSpec(
  input: AcpAgentInput,
  taken: readonly string[],
  notes: { terms: string; noKey: string; sandbox: string },
): ExtAgentSpec {
  const args = splitArguments(input.startArguments);
  if (!args) throw new Error("unbalanced quotes");
  const name = input.name.trim();
  return {
    id: acpAgentId(name, taken),
    display_name: name,
    executable: input.program.trim(),
    args,
    prompt_delivery: "protocol",
    output_format: "agent_client_protocol",
    env_passthrough: [],
    timeout_secs: 3600,
    max_output_bytes: 8 * 1024 * 1024,
    version_args: ["--version"],
    default_model: null,
    auth: {
      mode: "vendor_login",
      vendor_login: { status: "allowed" },
      api_key: { status: "not_allowed", reason: notes.noKey },
      terms_source: notes.terms,
      login: null,
      status: null,
      key: null,
    },
    run_style: "headless",
    max_concurrent_runs: 1,
    concurrency_warning_acknowledged: false,
    concurrency_group: null,
    custom_cli_acknowledged: true,
    api_key_exposure_acknowledged: false,
    sandbox_notes: notes.sandbox,
  };
}
