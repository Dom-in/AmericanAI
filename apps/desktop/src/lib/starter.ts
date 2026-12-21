/**
 * What the guided start hands to the chat it opens: who the owner is talking
 * to and what they said they want. Kept in this window's local storage until
 * the first message is sent. It sends nothing.
 */
const KEY = "aai.chat-starter";

export interface Starter {
  employeeId: string;
  employee: string;
  title: string;
  /** The owner's own words. */
  goal: string;
  /** The test provider answers: not a real AI. */
  demo: boolean;
  /** Made without an AI: nothing can answer until one is connected. */
  noAi: boolean;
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
    // Storage blocked: the chat opens without the welcome.
  }
}

export function starterFor(employeeId: string): Starter | null {
  try {
    const v = JSON.parse(store()?.getItem(KEY) ?? "null") as Partial<Starter> | null;
    if (v?.employeeId !== employeeId || typeof v.employee !== "string" || typeof v.title !== "string" || typeof v.goal !== "string") return null;
    return { employeeId, employee: v.employee, title: v.title, goal: v.goal, demo: v.demo === true, noAi: v.noAi === true };
  } catch {
    return null;
  }
}

export function clearStarter(employeeId: string): void {
  if (starterFor(employeeId)) store()?.removeItem(KEY);
}
