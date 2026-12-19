import type { Messages } from "../index";

/** Every de namespace, gathered so the language loads as one chunk when chosen. */
export default import.meta.glob<{ default: Messages }>("./de/*.ts", { eager: true });
