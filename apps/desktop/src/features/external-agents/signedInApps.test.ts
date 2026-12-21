import { describe, expect, it } from "vitest";
import type { ConnectionStatus } from "@/lib/api-ext-agents";
import { signedInApps, type SignedInAppFacts } from "./signedInApps";

const app = (name: string, connection: ConnectionStatus, over: Partial<SignedInAppFacts> = {}): SignedInAppFacts => ({ saved: true, enabled: true, connection, spec: { display_name: name }, ...over });

describe("signedInApps", () => {
  it("names only added, switched-on apps that are signed in or hold a key", () => {
    expect(
      signedInApps([
        app("Claude Code (your subscription)", { state: "signed_in" }),
        app("Key app", { state: "key_set" }),
        app("Signed out", { state: "not_signed_in" }),
        app("Off", { state: "signed_in" }, { enabled: false }),
        app("Never added", { state: "signed_in" }, { saved: false }),
      ]),
    ).toEqual(["Claude Code (your subscription)", "Key app"]);
  });
});
