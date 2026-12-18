import type { Messages } from "../index";

/** Every uk namespace, gathered so the language loads as one chunk when chosen. */
export default import.meta.glob<{ default: Messages }>("./uk/*.ts", { eager: true });
