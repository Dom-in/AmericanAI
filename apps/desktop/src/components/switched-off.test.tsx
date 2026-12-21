/** A button that is switched off says why, for the mouse, the keyboard and a screen reader. */
import type { ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { LOCALES, loadLocale, messagesOf } from "@/lib/i18n";
import { Button } from "./ui";

await Promise.all(LOCALES.map((l) => loadLocale(l.code)));

const html = (node: ReactElement) => renderToStaticMarkup(node);
const sources = import.meta.glob<string>("../features/**/*.tsx", { query: "?raw", import: "default", eager: true });

describe("a switched-off button", () => {
  it("keeps the focus and carries its reason", () => {
    const out = html(<Button why="Choose who does it first.">Start</Button>);
    expect(out).toContain('aria-disabled="true"');
    expect(out).not.toMatch(/\sdisabled=/);
    const id = /aria-describedby="([^"]+)"/.exec(out)?.[1];
    expect(out).toContain(`<span id="${id}" class="sr-only">Choose who does it first.</span>`);
  });

  it("does nothing when pressed, not even send its form", () => {
    const run = vi.fn();
    // The element Button builds inside its wrapper, with the props the browser would get.
    const wrapper = (Button as (p: object) => ReactElement<{ why: string; children: (off: object) => ReactElement<{ onClick: (e: object) => void }> }>)({ why: "No", type: "submit", onClick: run, children: "Save" });
    const Wrapper = wrapper.type as unknown as (p: object) => ReactElement<{ children: [ReactElement<{ onClick: (e: object) => void }>] }>;
    let button: ReactElement<{ onClick: (e: object) => void }> | undefined;
    const Probe = () => {
      button = Wrapper(wrapper.props).props.children[0];
      return button;
    };
    html(<Probe />);
    const preventDefault = vi.fn();
    button!.props.onClick({ preventDefault });
    expect(preventDefault).toHaveBeenCalledTimes(1);
    expect(run).not.toHaveBeenCalled();
  });

  it("is an ordinary button when there is no reason, and while it is busy", () => {
    for (const why of [false, null, ""] as const) expect(html(<Button why={why}>Save</Button>)).not.toContain("aria-disabled");
    const busy = html(<Button why="No" busy>Save</Button>);
    expect(busy).toMatch(/\sdisabled=""/);
    expect(busy).not.toContain("aria-describedby");
  });

  it("uses only reasons that exist in every language", () => {
    const used = new Set(Object.values(sources).flatMap((s) => [...s.matchAll(/t\("(whyOff\.\w+)"\)/g)].map((m) => m[1]!)));
    expect(used.size).toBeGreaterThan(15);
    for (const l of LOCALES) for (const key of used) expect(messagesOf(l.code).has(key), `${l.code} ${key}`).toBe(true);
    for (const key of [...messagesOf("en").keys()].filter((k) => k.startsWith("whyOff."))) expect(used.has(key), `${key} is not used`).toBe(true);
  });
});
