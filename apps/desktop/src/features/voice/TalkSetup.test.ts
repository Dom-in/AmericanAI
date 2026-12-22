/** The first-use window says what the button that opened it does. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { VoicePack } from "@/lib/api-voice";
import { TalkSetup, type TalkUse } from "./TalkSetup";

const pack = { id: "hearing", state: "missing", problem: null, download_bytes: 1000, missing_bytes: 1000, sources: [] } as unknown as VoicePack;

function setup(use?: TalkUse): string {
  const client = new QueryClient();
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(TalkSetup, { pack, use, onClose: () => undefined })));
}

describe("TalkSetup", () => {
  it("has its own text for holding to talk, a voice message and a conversation", () => {
    expect(setup()).toContain("Hold the microphone, speak, and let go.");
    const record = setup("record");
    expect(record).toContain("Send a voice message");
    expect(record).not.toContain("Hold the microphone");
    const converse = setup("converse");
    expect(converse).toContain("read aloud, like a phone call");
    expect(converse).not.toContain("Hold the microphone");
  });
});
