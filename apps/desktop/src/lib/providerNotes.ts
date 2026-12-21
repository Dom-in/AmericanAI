/**
 * What an AI service is and which plans do not work with it, in the chosen language.
 *
 * The English lives in the backend's catalogue (aai-gateway catalog.rs, catalog/hosts.rs). The services a
 * newcomer meets are translated here by `kind`; change both together. Any other is shown as the catalogue has it.
 */
import { tr } from "@/lib/i18n";

export function providerNote(d: { kind: string; notes: string }): string {
  return tr(`providerDashboard.note.${d.kind}`, d.notes);
}

export function plansNotFor(d: { kind: string; plans_not_to_use: string | null }): string | null {
  return d.plans_not_to_use === null ? null : tr(`providerDashboard.notFor.${d.kind}`, d.plans_not_to_use);
}
