import type { Messages } from "../index";

/** Every sv namespace, gathered so the language loads as one chunk when chosen. */
export default import.meta.glob<{ default: Messages }>("./sv/*.ts", { eager: true });
