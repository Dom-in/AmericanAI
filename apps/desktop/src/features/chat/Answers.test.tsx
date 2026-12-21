import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import type { ChatReply } from "@/lib/api-chat";
import { setLocale } from "@/lib/i18n";
import { EndedSilently, ReplyLine } from "./Answers";

afterEach(() => setLocale("en"));

const reply = (over: Partial<ChatReply>): ChatReply => ({
  id: "r1",
  path: "engine",
  state: "stopped",
  reason: null,
  waits_for: null,
  draft: null,
  message_id: null,
  task_id: null,
  run_id: null,
  model: null,
  steps: 0,
  tools: [],
  usage: null,
  sources: { documents: [], hidden: 0 },
  started_at: "2026-12-21T07:00:00Z",
  ended_at: "2026-12-21T07:01:00Z",
  ...over,
});

describe("the app's English reasons in the chat", () => {
  it("an answer that stopped says why in the chosen language", async () => {
    await setLocale("pl");
    const html = renderToStaticMarkup(<EndedSilently name="Ada" reply={reply({ reason: "the run failed" })} />);
    expect(html).not.toContain("the run failed");
    expect(html).toContain("Praca zatrzymała się z błędem.");
  });

  it("an answer that waits without a code says why in the chosen language", async () => {
    await setLocale("pl");
    const html = renderToStaticMarkup(<ReplyLine employeeId="e" name="Ada" reply={reply({ state: "waiting", ended_at: null, reason: "blocked; it needs your help" })} />);
    expect(html).not.toContain("it needs your help");
  });

  it("a cancelled task and an answer that could not be posted are translated too", async () => {
    await setLocale("pl");
    for (const reason of ["its task was cancelled", "the answer was not posted: too many messages in a short time; it is in the run"]) {
      const html = renderToStaticMarkup(<EndedSilently name="Ada" reply={reply({ reason })} />);
      expect(html, reason).not.toContain(reason);
    }
  });

  it("text the app does not know stays as it is", async () => {
    await setLocale("pl");
    const html = renderToStaticMarkup(<EndedSilently name="Ada" reply={reply({ reason: "the vendor app quit" })} />);
    expect(html).toContain("the vendor app quit");
  });
});
