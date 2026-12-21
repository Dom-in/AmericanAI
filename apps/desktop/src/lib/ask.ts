/**
 * A held tool call in the words of someone who has never heard of tools: "Felix wants to send changes
 * to GitHub". The tool's own name belongs in the details. Unit tested in `ask.test.ts`.
 */
import { t } from "@/lib/i18n";

const ASKS: readonly (readonly [RegExp, string])[] = [
  [/^(fs\.(read|list|search)|code\.|re\.)/, "read"],
  [/^(fs\.(write|edit)|docs\.write)/, "write"],
  [/^fs\.move/, "move"],
  [/^fs\.delete/, "delete"],
  [/^tests\./, "test"],
  [/^(shell|build)\./, "command"],
  [/^web\.search/, "search"],
  [/^(web\.fetch|http\.|browser)/, "web"],
  [/^git\.push/, "push"],
  [/^git\.(open_pull_request|pr)/, "pull"],
  [/^git\.commit/, "git"],
  [/^(task\.|employee\.assign)/, "task"],
  [/^(message|email)\./, "message"],
  [/^memory\.remember/, "memory"],
  [/^(plan|report)\./, "note"],
];

/** `name`: who asks; leave it out to put a link in its place with `rich`. */
export function askText(tool: string, name = "{name}"): string {
  const server = /^mcp\.([^.]+)/.exec(tool)?.[1];
  if (server) return t("lib.ask.connection", { name, what: server });
  return t(`lib.ask.${ASKS.find(([re]) => re.test(tool))?.[1] ?? "other"}`, { name });
}
