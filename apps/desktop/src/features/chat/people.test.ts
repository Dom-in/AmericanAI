import { describe, expect, it } from "vitest";
import type { ChatList, ChatRow } from "@/lib/api-chat";
import { NO_FILTER, archivedPeople, findPerson, foldText, groupPeople, peopleOf, plainPreview, previewText, rowTime, shownBody, unreadChats } from "./people";

const row = (id: string, name: string, over: Partial<ChatRow> = {}): ChatRow => ({
  employee_id: id,
  name,
  title: "Specialist",
  department_id: null,
  retired: false,
  channel_id: null,
  last_message: null,
  unread: 0,
  activity: { presence: "idle", reason: null, run_id: null, task_id: null },
  archived: false,
  ...over,
});
const said = (at: string, preview = "Hi", type: "owner" | "employee" = "employee"): ChatRow["last_message"] => ({
  id: `m-${at}`,
  author: type === "owner" ? { type } : { type, id: "x" },
  kind: "chat",
  preview,
  created_at: at,
});

const list: ChatList = {
  unread: 5,
  companies: [
    {
      id: "c1",
      name: "Studio",
      departments: [
        { id: "d1", name: "Design" },
        { id: "d2", name: "Empty team" },
      ],
      employees: [
        row("boss", "Nora", { title: "Team lead" }),
        row("a", "Łukasz", { department_id: "d1" }),
        row("b", "Mira", { department_id: "d1", unread: 4, last_message: said("2026-12-20T10:00:00Z") }),
        row("c", "Felix", { department_id: "d1", unread: 1, last_message: said("2026-12-20T12:00:00Z"), activity: { presence: "working", reason: null, run_id: "r", task_id: "t" } }),
        row("old", "Ewa", { department_id: "d1", retired: true, last_message: said("2026-12-01T12:00:00Z") }),
        row("gone", "Iris", { department_id: "removed" }),
      ],
    },
    { id: "c2", name: "Lab", departments: [{ id: "d9", name: "Research" }], employees: [row("z", "Oskar", { department_id: "d9" })] },
  ],
};

describe("groupPeople", () => {
  it("groups by team, newest conversation first, hiring order after that", () => {
    const groups = groupPeople(list, NO_FILTER);
    expect(groups.map((g) => g.title)).toEqual(["Studio", "Design", "Research", "No longer here"]);
    expect(groups[1]?.people.map((p) => p.name)).toEqual(["Felix", "Mira", "Łukasz"]);
    expect(groups[1]?.unread).toBe(5);
  });
  it("never loses a person whose team is unknown", () => {
    const shown = groupPeople(list, NO_FILTER).flatMap((g) => g.people.map((p) => p.employee_id));
    expect(shown.sort()).toEqual(peopleOf(list).map((p) => p.employee_id).sort());
    expect(groupPeople(list, NO_FILTER)[0]?.people.map((p) => p.name)).toEqual(["Nora", "Iris"]);
  });
  it("names the company on a team only when there are several companies", () => {
    expect(groupPeople(list, NO_FILTER)[1]?.companyName).toBe("Studio");
    expect(groupPeople({ ...list, companies: [list.companies[0]!] }, NO_FILTER)[1]?.companyName).toBeNull();
  });
  it("puts pinned people first, in the order they were pinned, and nowhere else", () => {
    const all = peopleOf(list);
    const [a, b] = [all[2]!.employee_id, all[0]!.employee_id];
    const groups = groupPeople(list, NO_FILTER, [a, "no-such-id", b]);
    expect(groups[0]).toMatchObject({ key: "pinned", title: "Pinned" });
    expect(groups[0]!.people.map((p) => p.employee_id)).toEqual([a, b]);
    expect(groups.flatMap((g) => g.people)).toHaveLength(all.length);
    expect(groupPeople(list, { ...NO_FILTER, text: "nobody" }, [a])).toEqual([]);
  });
  it("filters by tab, words, state and company", () => {
    const names = (f: object) => groupPeople(list, { ...NO_FILTER, ...f }).flatMap((g) => g.people.map((p) => p.name));
    expect(names({ tab: "unread" })).toEqual(["Felix", "Mira"]);
    expect(names({ text: "lukasz design" })).toEqual(["Łukasz"]);
    expect(names({ text: "TEAM LEAD" })).toEqual(["Nora"]);
    expect(names({ state: "working" })).toEqual(["Felix"]);
    expect(names({ companyId: "c2" })).toEqual(["Oskar"]);
    expect(names({ text: "nobody" })).toEqual([]);
  });
});

describe("rows", () => {
  it("counts conversations with something unread, not messages", () => {
    expect(unreadChats(list)).toBe(2);
    expect(unreadChats(undefined)).toBe(0);
  });
  it("finds a person with their team", () => {
    expect(findPerson(list, "z")).toMatchObject({ companyName: "Lab", teamName: "Research" });
    expect(findPerson(list, "nope")).toBeNull();
  });
  it("shows a message on one line without Markdown marks", () => {
    expect(plainPreview("## Plan\n\n1. **Check** the `page`\n- [docs](https://x.y)\n```ts\ncode\n```")).toBe("Plan Check the page docs code");
    expect(plainPreview("Here:\n\n| Name | Why |\n| --- | :---: |\n| A | b |")).toBe("Here: Name Why A b");
    // Cut off in the middle, as the list gets it.
    expect(plainPreview("Here is the page:\n\n```html\n<!doctype html>\n<html><head><style>body{")).toBe("Here is the page: HTML");
    expect(plainPreview("A:\n```svg\n<svg></svg>\n```\nDone.")).toBe("A: SVG Done.");
    expect(previewText(null)).toBe("No messages yet");
    expect(previewText(said("2026-12-20T10:00:00Z", "**Do** it", "owner"))).toBe("You: Do it");
  });
  it("shows a practice-mode line as one plain sentence, never the app's own words", () => {
    const line = "[mock:mock-fast] Practice mode: this is not a real AI. Nothing read your message, so this is not an answer.";
    const plain = "Practice mode: this is not a real AI, so nothing read your message and this is not an answer. Connect an AI to get real answers.";
    expect(shownBody(line, false)).toBe(plain);
    expect(previewText(said("2026-12-20T10:00:00Z", line))).toBe(plain);
    expect(previewText(said("2026-12-20T10:00:00Z", line))).not.toContain("mock");
    // The owner's own words, and an employee's ordinary text, stay as written.
    expect(shownBody(line, true)).toBe(line);
    expect(shownBody("See [mock:x] below", false)).toBe("See [mock:x] below");
  });
  it("keeps markup in an employee's text as text", () => {
    expect(plainPreview('<img src=x onerror="alert(1)">')).toBe('<img src=x onerror="alert(1)">');
  });
  it("gives the time today, then the day, then the date", () => {
    const now = new Date(2026, 11, 20, 15, 0);
    const at = (...d: [number, number, number, number, number]) => rowTime(new Date(...d).toISOString(), now);
    expect(at(2026, 11, 20, 9, 5)).toMatch(/9:05/);
    expect(at(2026, 11, 19, 23, 59)).toBe("Yesterday");
    expect(at(2026, 11, 16, 12, 0)).toBe("Wed");
    expect(at(2026, 10, 2, 12, 0)).toBe("Nov 2");
    expect(rowTime("not a date", now)).toBe("");
  });
  it("folds accents and case", () => {
    expect(foldText(" Żółć ÅSA ")).toBe("zolc asa");
  });
});

describe("archived conversations", () => {
  const withArchived = (ids: string[]): ChatList => ({
    ...list,
    companies: list.companies.map((c) => ({ ...c, employees: c.employees.map((e) => ({ ...e, archived: ids.includes(e.employee_id) })) })),
  });
  it("leave the groups, the pins and the unread count, and nobody is lost", () => {
    const archived = withArchived(["b", "z"]);
    const shown = groupPeople(archived, NO_FILTER, ["b"]).flatMap((g) => g.people.map((p) => p.employee_id));
    expect(shown).not.toContain("b");
    expect(shown).not.toContain("z");
    expect(groupPeople(archived, NO_FILTER, ["b"]).map((g) => g.key)).not.toContain("pinned");
    expect(archivedPeople(archived, NO_FILTER).map((p) => p.employee_id)).toEqual(["b", "z"]);
    expect([...shown, ...archivedPeople(archived, NO_FILTER).map((p) => p.employee_id)].sort()).toEqual(peopleOf(list).map((p) => p.employee_id).sort());
    expect(unreadChats(archived)).toBe(1);
  });
  it("are found by a search, and only matching ones", () => {
    const archived = withArchived(["b", "z"]);
    expect(archivedPeople(archived, { ...NO_FILTER, text: "oskar" }).map((p) => p.name)).toEqual(["Oskar"]);
    expect(archivedPeople(archived, { ...NO_FILTER, tab: "unread" }).map((p) => p.name)).toEqual(["Mira"]);
  });
});
