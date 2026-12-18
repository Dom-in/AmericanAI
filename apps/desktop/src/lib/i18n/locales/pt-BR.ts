import type { Messages } from "../index";

/** Every pt-BR namespace, gathered so the language loads as one chunk when chosen. */
export default import.meta.glob<{ default: Messages }>("./pt-BR/*.ts", { eager: true });
