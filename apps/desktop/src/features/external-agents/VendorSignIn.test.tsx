import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { VendorSignInView } from "@/lib/api-vendor-sign-in";
import { VendorSignInCard } from "./VendorSignIn";

const view = (over: Partial<VendorSignInView> = {}): VendorSignInView => ({
  agent_id: "claude-code",
  vendor: "Anthropic",
  app: "Claude Code",
  account_name: "Claude",
  opens_browser: true,
  installed: true,
  account: { state: "signed_out" },
  running: null,
  last: null,
  in_use: false,
  can_sign_out: true,
  has_api_key_page: true,
  default_for_new: false,
  employees_allowed: false,
  account_of: null,
  name: null,
  used_by: [],
  ...over,
});

const nothing = () => {};
const html = (over: Partial<VendorSignInView> = {}, extra: { onUseApiKey?: () => void; install?: string; employeesNote?: string; oneOfSeveral?: boolean } = {}) =>
  renderToStaticMarkup(
    <VendorSignInCard
      view={view(over)}
      onStart={nothing}
      onCancel={nothing}
      onSignOut={nothing}
      onDefault={nothing}
      onCheck={nothing}
      onOpenPage={nothing}
      onUseApiKey={extra.onUseApiKey}
      renderInstall={extra.install ? () => <b>{extra.install}</b> : undefined}
      employeesNote={extra.employeesNote}
      onRemove={over.account_of ? nothing : undefined}
      oneOfSeveral={extra.oneOfSeveral}
    />,
  ).replaceAll("&#x27;", "'");

const signedIn = (billing: "plan" | "api_key" | "other_provider" | "not_reported") => ({ state: "signed_in" as const, billing, ends_at: null });

describe("VendorSignInCard", () => {
  it("says whose website and whose app do the sign-in, and takes no input", () => {
    const out = html();
    expect(out).toContain("Use your Claude account");
    expect(out).toContain("You sign in on Anthropic's website. AmericanAI never sees your password.");
    expect(out).toContain("Works through Anthropic's Claude Code app on this PC.");
    expect(out).toContain("Continue with Claude</span></button>");
    expect(out).not.toMatch(/sign in with/i);
    expect(out).not.toContain("<input");
  });

  it("keeps the API key apart and says it is billed per use", () => {
    expect(html()).toContain("Billed per use by Anthropic, separately from any plan.");
    expect(html()).not.toContain("Add an API key");
    expect(html({}, { onUseApiKey: nothing })).toContain("Add an API key");
    expect(html({ has_api_key_page: false })).not.toContain("Billed per use");
  });

  it("explains a missing app, with room for another installer", () => {
    const missing = { installed: false, account: { state: "not_installed" as const } };
    expect(html(missing)).toContain("Open the download page");
    expect(html(missing)).not.toContain("Continue with Claude");
    const own = html(missing, { install: "installer" });
    expect(own).toContain("<b>installer</b>");
    expect(own).not.toContain("Open the download page");
  });

  it("offers Cancel and the vendor's own window while it waits", () => {
    const until = "2026-12-20T15:00:00Z";
    const browser = html({ account: null, running: { via: "browser", until } });
    expect(browser).toContain("Finish signing in in your browser");
    expect(browser).toContain("never here");
    expect(browser).toContain("Cancel");
    const window = html({ account: null, running: { via: "window", until } });
    expect(window).toContain("Finish signing in in the Claude Code window");
    expect(window).not.toContain("Open the Claude Code window");
  });

  it.each([
    ["cancelled", "Sign-in cancelled."],
    ["stopped", "emergency stop"],
    ["timed_out", "time ran out"],
    ["offline", "cannot be reached"],
    ["not_finished", "closed before"],
    ["unconfirmed", "does not say"],
    ["failed", "could not be started"],
  ] as const)("says how a sign-in ended: %s", (last, text) => {
    expect(html({ last })).toContain(text);
  });

  it("shows who pays once connected, and never an unreported plan", () => {
    const plan = html({ in_use: true, account: signedIn("plan"), last: "signed_in" });
    expect(plan).toContain("Used through Claude Code, with your plan's limits.");
    expect(plan).toContain("Sign out");
    expect(plan).not.toContain("Continue with Claude");
    const key = html({ in_use: true, account: signedIn("api_key") });
    expect(key).toContain("billed per use, not from a plan");
    // The owner's own account is still on offer then.
    expect(key).toContain("Continue with Claude");
    expect(html({ in_use: true, can_sign_out: false, account: signedIn("not_reported") })).not.toContain("Sign out");
  });

  it("offers the default for new employees only when it would have an effect", () => {
    const connected = { in_use: true, account: signedIn("plan") };
    expect(html(connected)).not.toContain("New employees use it");
    expect(html({ ...connected, employees_allowed: true })).toContain("New employees use it");
  });

  it("says where to allow employees only once connected and while no company does", () => {
    const note = { employeesNote: "Choose who may use it" };
    const connected = { account: signedIn("plan"), in_use: true };
    expect(html(connected, note)).toContain("Choose who may use it");
    expect(html({ ...connected, employees_allowed: true }, note)).not.toContain("Choose who may use it");
    expect(html({}, note)).not.toContain("Choose who may use it");
  });

  it("names a further account, says to check the browser, and can remove it", () => {
    const work = { agent_id: "claude-code-account-1", account_of: "claude-code", name: "Work" };
    const out = html(work);
    expect(out).toContain("Claude Code: Work");
    expect(out).toContain("still be signed in to another account");
    expect(out).toContain("Remove</span></button>");
    // The key belongs to the vendor, not to one more account.
    expect(out).not.toContain("Billed per use");
    expect(html({ ...work, account: null, running: { via: "browser", until: "2026-12-20T15:00:00Z" } })).toContain("which one it shows");
    const on = html({ ...work, account: signedIn("plan"), in_use: true, employees_allowed: true }, { employeesNote: "Who uses it" });
    expect(on).toContain("Who uses it");
    expect(on).toContain("Remove</span></button>");
  });

  it("never offers to remove the account the app itself uses, and says which one it is among several", () => {
    const connected = { account: signedIn("plan"), in_use: true };
    expect(html(connected)).not.toContain("Remove</span>");
    expect(html(connected)).not.toContain("everywhere else on this computer");
    expect(html(connected, { oneOfSeveral: true })).toContain("everywhere else on this computer");
  });
});
