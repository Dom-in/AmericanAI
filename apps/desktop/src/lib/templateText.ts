/**
 * The built-in company templates (crates/aai-org/src/templates) are written in English, and a company
 * made from one keeps that text: its description, mission and the names of its departments. Text that
 * is still exactly the template's is shown in the chosen language; anything a person wrote or changed
 * is shown as written. What is stored, and what the employees read, stays as it is.
 */
import { messagesOf, t } from "@/lib/i18n";

let keys: Map<string, string> | null = null;

/** English text -> its `companyTemplates.*` key. The English messages are the templates' own words (tested). */
function keyOf(text: string): string | undefined {
  if (!keys) {
    keys = new Map();
    for (const [key, message] of messagesOf("en")) if (key.startsWith("companyTemplates.") && typeof message === "string") keys.set(message, key);
  }
  return keys.get(text);
}

/** A template's name, description, mission, first task or department name, in the chosen language. */
export function templateText(text: string): string {
  const key = keyOf(text);
  return key ? t(key) : text;
}

/** A template in the picker, in the chosen language. */
export function localTemplate<T extends { name: string; description: string; departments: string[]; mission?: string | null }>(template: T): T {
  return { ...template, name: templateText(template.name), description: templateText(template.description), departments: template.departments.map(templateText), ...(template.mission ? { mission: templateText(template.mission) } : {}) };
}
