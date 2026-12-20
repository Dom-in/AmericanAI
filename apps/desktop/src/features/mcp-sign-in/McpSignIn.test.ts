import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { issuerHost, type SignInPlan, type SignInStatus } from "@/lib/api-mcp-sign-in";
import { McpSignIn } from "./McpSignIn";
import { OwnClientFields, PlanFacts } from "./SignInDialog";

const render = (el: ReactElement) => renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, el));

const status = (over: Partial<SignInStatus> = {}): SignInStatus => ({
  state: "signed_in",
  issuer: "https://auth.example.com/tenant",
  scopes: ["tools:read"],
  missing_scopes: [],
  signed_in_by: "user:owner",
  signed_in_at: "2026-12-20T10:00:00Z",
  ...over,
});

const row = (signIn: SignInStatus | null, canSignIn = true) => render(createElement(McpSignIn, { serverId: "s", serverName: "Issues", signIn, canSignIn, onChanged: () => undefined }));

const plan: SignInPlan = { issuer: "https://auth.example.com/tenant", page_host: "auth.example.com", scopes: ["tools:read"], needs_own_client: false, own_client_redirect_uri: "http://127.0.0.1:47621/callback" };

describe("McpSignIn", () => {
  it("shows nothing for local programs and servers with a typed-in token", () => {
    expect(row(null, false)).toBe("");
  });

  it("offers one step per state", () => {
    const none = row(null);
    expect(none).toContain("Sign in with the browser");
    expect(none).not.toContain("Sign out");
    const ok = row(status());
    expect(ok).toContain("Signed in");
    expect(ok).toContain("auth.example.com");
    expect(ok).not.toContain("Sign in again");
    const ended = row(status({ state: "ended" }));
    expect(ended).toContain("Sign in again");
    expect(ended).toContain("Sign out");
    expect(row(status({ state: "needs_more_access", missing_scopes: ["tools:write"] }))).toContain("tools:write");
  });
});

describe("before the browser opens", () => {
  it("says where the owner signs in and what is asked for, as text", () => {
    const html = render(createElement(PlanFacts, { plan: { ...plan, scopes: ["tools:read", "<b>x</b>"] } }));
    expect(html).toContain("auth.example.com");
    expect(html).toContain("tools:read");
    expect(html).not.toContain("<b>x</b>");
  });

  it("names the page the browser opens and warns when it is not at the service's own address", () => {
    const same = render(createElement(PlanFacts, { plan }));
    expect(same).not.toContain('role="alert"');
    const other = render(createElement(PlanFacts, { plan: { ...plan, page_host: "login.example.net" } }));
    expect(other).toContain("Your browser will open login.example.net.");
    expect(other).toContain('role="alert"');
    // The page may be a well-known company's; the service gets the access, so that is whom to trust.
    expect(other).toContain("This page belongs to login.example.net, but the access goes to auth.example.com. Continue only if you trust auth.example.com.");
  });

  it("shows the return address and hides the app secret while typing", () => {
    const html = render(createElement(OwnClientFields, { plan, client: { id: "", secret: null }, onChange: () => undefined }));
    expect(html).toContain("http://127.0.0.1:47621/callback");
    expect(html).toContain('type="password"');
  });

  it("falls back to the whole text when the service's name is no address", () => {
    expect(issuerHost("https://auth.example.com:8443/x")).toBe("auth.example.com:8443");
    expect(issuerHost("nonsense")).toBe("nonsense");
  });
});
