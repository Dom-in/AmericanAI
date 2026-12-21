import { describe, expect, it } from "vitest";
import { askText } from "./ask";

describe("what an employee asks for", () => {
  it.each([
    ["git.push", "Felix wants to send changes to GitHub"],
    ["git.open_pull_request", "Felix wants to propose changes on GitHub"],
    ["git.commit", "Felix wants to save changes in the project"],
    ["shell.run", "Felix wants to run a command on this PC"],
    ["fs.write", "Felix wants to change files"],
    ["fs.delete", "Felix wants to delete files"],
    ["message.send", "Felix wants to send a message"],
    ["mcp.calendar.add_event", "Felix wants to use calendar"],
    ["fs.format_disk", "Felix wants to do something that needs your OK"],
    ["git.reset", "Felix wants to do something that needs your OK"],
  ])("%s", (tool, text) => {
    expect(askText(tool, "Felix")).toBe(text);
  });

  it("leaves room for a link where the name goes", () => {
    expect(askText("git.push")).toBe("{name} wants to send changes to GitHub");
  });
});
