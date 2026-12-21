/**
 * Rendering tests: vitest runs in node without a DOM library, so these render
 * the panel to static markup with the bot's state already in the query cache.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { DiscordApi, DiscordStatus } from "@/lib/api-discord";
import { DiscordBotPanel, discordState } from "./DiscordBotPanel";

const OFF: DiscordStatus = {
  enabled: false,
  paused: false,
  online: false,
  last_error: null,
  bot: null,
  invite_url: null,
  people: [],
  channels: [],
  pairing_active: false,
  pairing_expires_at: null,
  pairing_burnt_at: null,
  queued_messages: 0,
  approver: null,
};
const ON: DiscordStatus = {
  ...OFF,
  enabled: true,
  online: true,
  bot: { application_id: "1200000000000000001", bot_user_id: "1200000000000000002", name: "Office", is_public: false },
  invite_url: "https://discord.com/oauth2/authorize?client_id=1200000000000000001&scope=bot&permissions=3072",
};
const me = { user_id: "175928847299117063", label: "Me", paired_at: "2026-12-20T10:00:00Z" };
const team = { channel_id: "1200000000000000003", guild_id: "1200000000000000004", name: "team", details: false };

const api = (): DiscordApi => {
  const never = () => new Promise<never>(() => {});
  const names = ["status", "setup", "addPerson", "removePerson", "pair", "cancelPairing", "addChannel", "setDetails", "removeChannel", "setApprover", "pause", "resume", "disable", "events"];
  return Object.fromEntries(names.map((n) => [n, vi.fn(never)])) as unknown as DiscordApi;
};

function render(status: DiscordStatus | null, role?: string) {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  if (status) client.setQueryData(["discord-bot"], status);
  if (role) client.setQueryData(["session"], { mode: "locked", locked: false, user: { id: "u", display_name: "U", role }, candidates: [], idle_timeout_secs: 0, available: true });
  const html = renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(DiscordBotPanel, { api: api() })));
  return { html, text: html.replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/\s+/g, " ").trim() };
}

describe("DiscordBotPanel", () => {
  it("shows a skeleton until the backend answers", () => {
    expect(render(null).html).toContain("skeleton");
  });

  it("guides through the set-up, with a hidden token field", () => {
    const { html, text } = render(OFF);
    expect(html).toContain('href="https://discord.com/developers/applications"');
    expect(text).toContain("Reset Token");
    expect(text).toContain("not yet with the real Discord");
    expect(html).toContain('type="password"');
    expect(text).not.toContain("Who may write to it");
  });

  it("asks for an account first, then for the code", () => {
    expect(render(ON).text).toContain("Next: add yourself to the list");
    const waiting = render({ ...ON, people: [{ ...me, paired_at: null }] }).text;
    expect(waiting).toContain("Next: confirm your account with a code");
    expect(waiting).toContain("Not confirmed yet");
    expect(waiting).toContain("Show a code");
  });

  it("shows who and where, and says who sees the answers", () => {
    const s = { ...ON, people: [me], channels: [team] };
    const { html, text } = render(s);
    expect(text).toContain("Connected");
    expect(text).toContain("175928847299117063");
    expect(text).not.toContain("Show a code");
    expect(text).toContain("#team");
    expect(html).toContain('aria-checked="false"');
    expect(text).toContain("Answers come to you as a direct message.");
    expect(render({ ...s, channels: [{ ...team, details: true }] }).text).toContain("Everyone who can read this channel sees the answers.");
    expect(html).toContain("permissions=3072");
  });

  it("keeps approvals from Discord off until the owner picks a confirmed account", () => {
    const friend = { user_id: "175928847299117064", label: "Friend", paired_at: null };
    expect(render({ ...ON, people: [friend] }).text).not.toContain("Approvals from Discord");
    const off = render({ ...ON, people: [me, friend] });
    expect(off.text).toContain("Approvals from Discord");
    expect(off.text).toContain("Me may approve and deny");
    expect(off.text).not.toContain("Friend may approve");
    expect(off.text).toContain("Off: approvals are decided only in the app.");
    expect(off.text).not.toContain("approve K7QX-2MPA");
    const on = render({ ...ON, people: [me], approver: me.user_id });
    expect(on.html).toContain('aria-checked="true"');
    expect(on.text).toContain("Each code works once");
    expect(on.text).toContain("approve K7QX-2MPA");
    expect(on.text).toContain("deny K7QX-2MPA");
    // Others may switch it off, never on.
    const viewer = render({ ...ON, people: [me] }, "viewer").html;
    expect(viewer).toMatch(/aria-checked="false"[^>]*disabled/);
    expect(render({ ...ON, people: [me], approver: me.user_id }, "viewer").html).not.toMatch(/aria-checked="true"[^>]*disabled/);
  });

  it("warns about a bot anyone can add", () => {
    expect(render(ON).text).not.toContain("Anyone can add this bot");
    expect(render({ ...ON, bot: { ...ON.bot!, is_public: true } }).text).toContain("Anyone can add this bot");
  });

  it("shows an error and offers resume, also while paused", () => {
    const s = { ...ON, people: [me], last_error: "the bot token was refused" };
    expect(render(s).text).toContain("Last error: the bot token was refused");
    expect(render(s).text).toContain("Resume");
    expect(discordState({ ...ON, people: [me], paused: true })).toBe("paused");
    expect(discordState({ ...ON, people: [me], online: false })).toBe("offline");
  });

  it("lets only the owner change who is heard or where answers go", () => {
    const s = { ...ON, people: [me, { ...me, user_id: "175928847299117064", paired_at: null }], channels: [team, { ...team, channel_id: "1200000000000000009", name: "office", details: true }] };
    for (const role of ["admin", "manager", "member", "viewer"]) {
      expect(render(OFF, role).html).not.toContain('type="password"');
      const { html, text } = render(s, role);
      expect(text).toContain("Only the owner can set up the bot");
      expect(text).toContain("Pause");
      for (const hidden of ["Remove", "Add to the list", "Add channel", "Show a code", "Turn off", "Add the bot to your server"]) expect(text).not.toContain(hidden);
      // Answers can be kept out of a channel, not let in.
      expect(html).toMatch(/aria-checked="false"[^>]*disabled/);
      expect(html).not.toMatch(/aria-checked="true"[^>]*disabled/);
    }
    const owner = render(s, "owner").text;
    expect(owner).toContain("Remove");
    expect(owner).not.toContain("Only the owner");
  });
});

