import { describe, expect, it } from "vitest";
import list from "../../src-tauri/commands.list?raw";

const capabilities = import.meta.glob<{ permissions: (string | { identifier: string })[] }>("../../src-tauri/capabilities/*.json", {
  eager: true,
  import: "default",
});

/** Every `#[tauri::command]` in commands.list must also be allowed for a window; otherwise the real app refuses it. */
describe("backend commands", () => {
  const commands = list.split(/\r?\n/).filter((line) => line.trim() !== "" && !line.startsWith("#"));
  const allowed = new Set(Object.values(capabilities).flatMap((file) => file.permissions.map((p) => (typeof p === "string" ? p : p.identifier))));

  it("are read from the list and the capability files", () => {
    expect(commands.length).toBeGreaterThan(100);
    expect(allowed.size).toBeGreaterThan(100);
  });

  it("are all allowed for a window", () => {
    expect(commands.filter((name) => !allowed.has(`allow-${name.trim().replaceAll("_", "-")}`))).toEqual([]);
  });
});
