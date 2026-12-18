import type { Messages } from "../index";

/** Every fr namespace, gathered so the language loads as one chunk when chosen. */
export default import.meta.glob<{ default: Messages }>("./fr/*.ts", { eager: true });
