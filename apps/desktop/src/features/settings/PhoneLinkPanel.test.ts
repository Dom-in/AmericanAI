/**
 * Rendering tests: vitest runs in node without a DOM library, so these render
 * the panel to static markup with the link state already in the query cache.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { PhoneLinkApi, PhoneLinkStatus } from "@/lib/api-ownerlink";
import { PhoneLinkPanel } from "./PhoneLinkPanel";

const OFF: PhoneLinkStatus = {
  channel: "telegram",
  name: "Telegram phone approvals",
  description: "",
  status: "not_set_up",
  status_label: "Not set up",
  enabled: false,
  paired: false,
  paused: false,
  pairing_active: false,
  pairing_expires_at: null,
  pairing_burnt_at: null,
  paired_at: null,
  sender_fingerprint: null,
  last_error: null,
  queued_messages: 0,
};

const api = (): PhoneLinkApi => {
  const never = () => new Promise<never>(() => {});
  return { status: vi.fn(never), setup: vi.fn(never), pair: vi.fn(never), cancelPairing: vi.fn(never), unpair: vi.fn(never), pause: vi.fn(never), resume: vi.fn(never), test: vi.fn(never), disable: vi.fn(never), events: vi.fn(never) };
};

function render(status: PhoneLinkStatus | null, role?: string) {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  if (status) client.setQueryData(["phone-link"], status);
  if (role) client.setQueryData(["session"], { mode: "locked", locked: false, user: { id: "u", display_name: "U", role }, candidates: [], idle_timeout_secs: 0, available: true });
  const html = renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(PhoneLinkPanel, { api: api() })));
  return { html, text: html.replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/\s+/g, " ").trim() };
}

describe("PhoneLinkPanel", () => {
  it("shows a skeleton until the backend answers", () => {
    expect(render(null).html).toContain("skeleton");
  });

  it("offers set-up while the link is off", () => {
    const { text } = render(OFF);
    expect(text).toContain("Not set up");
    expect(text).toContain("Set up");
    expect(text).not.toContain("Unpair");
  });

  it("shows the paired phone's fingerprint and the desk actions", () => {
    const { text } = render({ ...OFF, status: "paired", enabled: true, paired: true, sender_fingerprint: "0123456789ab", paired_at: "2026-12-18T10:00:00Z", queued_messages: 2 });
    expect(text).toContain("Paired");
    expect(text).toContain("0123456789ab");
    expect(text).toContain("Send test message");
    expect(text).toContain("Unpair");
    expect(text).toContain("Turn off");
  });

  it("says when a pairing code was burnt", () => {
    const { text } = render({ ...OFF, enabled: true, pairing_burnt_at: "2026-12-18T10:00:00Z" });
    expect(text).toContain("too many wrong codes");
    expect(text).toContain("Pair phone");
  });

  it("shows the error and offers resume", () => {
    const { text } = render({ ...OFF, status: "error", enabled: true, paired: true, last_error: "the bot token was refused" });
    expect(text).toContain("Last error: the bot token was refused");
    expect(text).toContain("Resume");
  });

  it("shows the set-up only to the owner, and lets anyone pause", () => {
    const on = { ...OFF, status: "paired" as const, enabled: true, paired: true };
    for (const role of ["admin", "manager", "member", "viewer"]) {
      expect(render(OFF, role).text).not.toContain("Set up");
      const { text } = render(on, role);
      expect(text).toContain("Only the owner can set this up");
      expect(text).toContain("Pause");
      for (const hidden of ["Pair another phone", "Unpair", "Turn off", "Send test message"]) expect(text).not.toContain(hidden);
    }
    expect(render(on, "owner").text).toContain("Unpair");
    expect(render(on, "owner").text).not.toContain("Only the owner");
  });
});
