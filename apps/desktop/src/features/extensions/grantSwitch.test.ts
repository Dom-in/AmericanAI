import { MutationObserver, QueryClient } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { extensionsApi, type ExtensionGrant } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { GRANTS_KEY } from "@/lib/grants";
import { grantSwitch } from "./grantSwitch";

describe("the switch of one app or skill", () => {
  it("sends what was shown and loads the lists again, also after a refusal", async () => {
    const set = vi.spyOn(extensionsApi, "setGrant");
    const g = { tool: "mcp.notes" } as ExtensionGrant;
    for (const refused of [false, true]) {
      if (refused) set.mockRejectedValueOnce(new Error("what comes into effect with this has changed"));
      else set.mockResolvedValueOnce(null);
      const client = new QueryClient();
      const lists = [queryKeys.extensionGrants("c", "e"), [...queryKeys.org, "x"], [...GRANTS_KEY, "unasked", "e"]];
      for (const key of lists) client.setQueryData(key, []);
      const done = new MutationObserver(client, grantSwitch(client, "c", "e", ["shell.run"])).mutate({ g, on: true });
      if (refused) await expect(done).rejects.toThrow("has changed");
      else await done;
      expect(set).toHaveBeenLastCalledWith("c", "e", "mcp.notes", true, ["shell.run"]);
      for (const key of lists) expect(client.getQueryState(key)?.isInvalidated, `${key.join()} ${refused}`).toBe(true);
    }
  });
});
