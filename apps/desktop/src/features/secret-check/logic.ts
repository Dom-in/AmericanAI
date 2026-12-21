import { t } from "@/lib/i18n";

/** What the check found, in plain words. Kinds come from aai-security; an unknown one is a key. */
const GROUPS: readonly (readonly [RegExp, string])[] = [
  [/private_key/, "privateKey"],
  [/^stored_credential$/, "stored"],
  [/^repository_rule$/, "rule"],
  [/^named_value$|password|in_url/, "password"],
];

/** Part of what would be sent could not be read. */
const INCOMPLETE = "check_incomplete";

/** Every kind found, each said once. Empty when the check only could not finish. */
export function foundText(kinds: readonly string[]): string[] {
  const groups = kinds.filter((k) => k !== INCOMPLETE).map((k) => GROUPS.find(([re]) => re.test(k))?.[1] ?? "accessKey");
  // The project's own rule adds nothing when the kind is known.
  const known = groups.filter((g) => g !== "rule");
  return [...new Set(known.length > 0 ? known : groups)].map((g) => t(`secretCheck.kind.${g}`));
}
