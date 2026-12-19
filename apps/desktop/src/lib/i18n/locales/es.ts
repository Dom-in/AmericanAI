import type { Messages } from "../index";

/** Every es namespace, gathered so the language loads as one chunk when chosen. */
export default import.meta.glob<{ default: Messages }>("./es/*.ts", { eager: true });
