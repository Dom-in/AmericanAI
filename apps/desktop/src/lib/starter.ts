/**
 * What the guided start hands to the chat it opens: who the owner is talking
 * to and what they said they want. Kept in this window's local storage until
 * the first message is sent; it only fills the message box, it sends nothing.
 */
const KEY = "aai.chat-starter";

export interface Starter {
  conversationId: string;
  employee: string;
  title: string;
  /** The owner's own words. */
  goal: string;
}

function store(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

export function saveStarter(s: Starter): void {
  try {
    store()?.setItem(KEY, JSON.stringify(s));
  } catch {
    // Storage blocked: the chat opens with an empty message box.
  }
}

export function starterFor(conversationId: string): Starter | null {
  try {
    const v = JSON.parse(store()?.getItem(KEY) ?? "null") as Partial<Starter> | null;
    if (v?.conversationId !== conversationId || typeof v.employee !== "string" || typeof v.title !== "string" || typeof v.goal !== "string") return null;
    return { conversationId, employee: v.employee, title: v.title, goal: v.goal };
  } catch {
    return null;
  }
}

export function clearStarter(conversationId: string): void {
  if (starterFor(conversationId)) store()?.removeItem(KEY);
}
