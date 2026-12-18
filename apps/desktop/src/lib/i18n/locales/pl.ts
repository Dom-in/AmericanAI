import type { Messages } from "../index";

/** Every pl namespace, gathered so the language loads as one chunk when chosen. */
export default import.meta.glob<{ default: Messages }>("./pl/*.ts", { eager: true });
