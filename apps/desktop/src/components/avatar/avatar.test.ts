import { createElement, type ComponentProps } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import css from "@/styles/tokens.css?raw";
import avatarCss from "./avatar.css?raw";
import { Avatar } from "@/components/work";
import { AvatarStack, Bird, CompanyAvatar, EmployeeAvatar, GroupAvatar, House } from "./index";
import { GROUNDS, PLUMAGE, TRIMS } from "./palette";
import { birdTraits, houseTraits } from "./traits";

const ids = Array.from({ length: 200 }, (_, i) => `employee-${i}`);
const bird = (id: string) => renderToStaticMarkup(createElement(Bird, { id }));
const employee = (props: Partial<ComponentProps<typeof EmployeeAvatar>> = {}) => renderToStaticMarkup(createElement(EmployeeAvatar, { id: "e1", name: "Ada", ...props }));
/** The text a screen reader gets: everything outside aria-hidden parts. */
const spoken = (html: string) => /<span class="sr-only">([^<]*)<\/span>/.exec(html)?.[1] ?? "";

describe("the same id", () => {
  it("gives the same picture every time", () => {
    for (const id of ids.slice(0, 20)) expect(bird(id)).toBe(bird(id));
    expect(renderToStaticMarkup(createElement(House, { id: "c1" }))).toBe(renderToStaticMarkup(createElement(House, { id: "c1" })));
  });

  // Pinned on purpose. If this fails, every employee the owner already knows has changed face.
  it("gives the same traits in every version", () => {
    expect([birdTraits("employee-1"), birdTraits("0193a7c2-5b1e-7c44-9f0d-2b6a1e8d4c11"), houseTraits("company-1")]).toMatchInlineSnapshot(`
      [
        {
          "beak": "spoon",
          "body": "heron",
          "crest": "puff",
          "eye": "ring",
          "ground": "orchid",
          "marking": "speckles",
          "plumage": "blush",
          "trim": "lilac",
        },
        {
          "beak": "sickle",
          "body": "finch",
          "crest": "swept",
          "eye": "ring",
          "ground": "moss",
          "marking": "speckles",
          "plumage": "blush",
          "trim": "lemon",
        },
        {
          "door": "round",
          "ground": "plum",
          "plumage": "lemon",
          "roof": "arch",
          "trim": "aqua",
          "wall": "base",
        },
      ]
    `);
  });
});

describe("different ids", () => {
  it("give 200 employees 200 different birds", () => {
    const looks = new Set(ids.map((id) => JSON.stringify(birdTraits(id))));
    expect(looks.size).toBe(200);
  });

  it("use every shape and colour, none of them much too often", () => {
    const all = ids.map(birdTraits);
    for (const trait of ["ground", "plumage", "body", "beak", "crest", "marking", "eye"] as const) {
      const counts = new Map<string, number>();
      for (const t of all) counts.set(t[trait], (counts.get(t[trait]) ?? 0) + 1);
      const expected = { ground: 10, plumage: 7, body: 7, beak: 6, crest: 7, marking: 7, eye: 3 }[trait];
      expect(counts.size, trait).toBe(expected);
      expect(Math.max(...counts.values()), trait).toBeLessThan((200 / expected) * 1.8);
    }
  });

  it("tell 50 employees apart by what still shows at 20px: ground, plumage and outline", () => {
    for (const start of [0, 50, 100, 150]) {
      const seen = new Set(ids.slice(start, start + 50).map((id) => { const t = birdTraits(id); return `${t.ground}/${t.plumage}/${t.body}`; }));
      expect(seen.size).toBeGreaterThanOrEqual(46);
    }
  });
});

type Rgb = [number, number, number];
const linear = (hex: string) => [1, 3, 5].map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255).map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)) as Rgb;
const luminance = (hex: string) => { const [r, g, b] = linear(hex); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
const contrast = (a: string, b: string) => { const [x, y] = [luminance(a), luminance(b)]; return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
function oklab(hex: string): Rgb {
  const [r, g, b] = linear(hex);
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
}
const distance = (a: string, b: string) => Math.hypot(...oklab(a).map((v, i) => v - oklab(b)[i]!));
/** Every hex value a token has in any theme. */
const tokens = (...names: string[]) => names.flatMap((n) => [...css.matchAll(new RegExp(`${n}:\\s*(#[0-9a-fA-F]{6})`, "g"))].map((m) => m[1]!));

describe("colours", () => {
  it("hold 3:1 on every surface of both themes", () => {
    const surfaces = tokens("--bg-chrome", "--bg-app", "--bg-surface", "--bg-raised", "--bg-hover");
    expect(surfaces).toHaveLength(10);
    for (const [name, ground] of Object.entries(GROUNDS)) for (const bg of surfaces) expect(contrast(ground, bg), `${name} on ${bg}`).toBeGreaterThanOrEqual(3);
  });

  it("show the bird at 3:1 on its ground, and its beak and crest at 2.5:1", () => {
    for (const ground of Object.values(GROUNDS)) {
      for (const [name, { body }] of Object.entries(PLUMAGE)) expect(contrast(body, ground), name).toBeGreaterThanOrEqual(3);
      for (const [name, trim] of Object.entries(TRIMS)) expect(contrast(trim, ground), name).toBeGreaterThanOrEqual(2.5);
    }
  });

  it("stay clear of the status colours and of the owner's orange", () => {
    // Both the clay of today and the brighter orange planned for the owner's messages.
    const orange = [...css.matchAll(/data-accent="clay"\][^{]*\{[^}]*?--accent:\s*(#[0-9a-fA-F]{6})/g)].map((m) => m[1]!);
    expect(orange).toHaveLength(2);
    const reserved = [...tokens("--ok", "--warn", "--danger", "--info"), ...orange, "#f08a24", "#e0641a"];
    expect(reserved).toHaveLength(12);
    const ours = [...Object.values(GROUNDS), ...Object.values(PLUMAGE).map((p) => p.body), ...Object.values(TRIMS)];
    for (const mine of ours) for (const theirs of reserved) expect(distance(mine, theirs), `${mine} near ${theirs}`).toBeGreaterThan(0.1);
  });

  it("never give a bird trim of its own body colour", () => {
    for (const { body, trims } of Object.values(PLUMAGE)) for (const trim of trims) expect(distance(TRIMS[trim], body), `${trim} on ${body}`).toBeGreaterThan(0.06);
  });
});

describe("what a screen reader hears", () => {
  it("is the name, then the state in words", () => {
    expect(spoken(employee())).toBe("Ada");
    expect(spoken(employee({ working: true, unread: 3 }))).toBe("Ada, working, 3 unread messages");
    expect(spoken(employee({ unread: 1 }))).toBe("Ada, 1 unread message");
  });

  it("leaves out a name written beside it, but never the state", () => {
    expect(employee({ decorative: true })).not.toContain("sr-only");
    expect(spoken(employee({ decorative: true, unread: 128 }))).toBe("128 unread messages");
  });

  it("names a group, or its members", () => {
    const people = ["Ada", "Bruno", "Chidi", "Dana", "Emil"].map((name) => ({ id: name, name }));
    expect(spoken(renderToStaticMarkup(createElement(GroupAvatar, { people, name: "Launch", working: true })))).toBe("Launch, working");
    expect(spoken(renderToStaticMarkup(createElement(GroupAvatar, { people })))).toBe("Ada, Bruno, Chidi and 2 more");
    expect(spoken(renderToStaticMarkup(createElement(AvatarStack, { people, max: 2 })))).toBe("Ada, Bruno and 3 more");
    expect(spoken(renderToStaticMarkup(createElement(CompanyAvatar, { id: "c", name: "Acme" })))).toBe("Acme");
  });

  it("hides the drawing itself", () => {
    expect(bird("e1")).toMatch(/^<svg[^>]*aria-hidden="true"/);
  });
});

describe("the shared Avatar of the work screens", () => {
  const shared = (props: ComponentProps<typeof Avatar>) => renderToStaticMarkup(createElement(Avatar, props));

  it("draws from the id, and from the name until a screen passes one", () => {
    expect(shared({ name: "Ada", id: "e1" })).toBe(shared({ name: "Ada Lovelace", id: "e1" }));
    expect(shared({ name: "Ada" })).toBe(shared({ name: " Ada " }));
    expect(shared({ name: "Ada" })).not.toBe(shared({ name: "Bruno" }));
  });

  it("gives nobody no face", () => {
    for (const name of ["?", ""]) expect(shared({ name })).not.toContain("<svg");
  });
});

describe("badge and working ring", () => {
  it("shows nothing for zero, the count, and 99+ above 99", () => {
    expect(employee({ unread: 0 })).not.toContain("ava-badge");
    expect(employee({ unread: 7 })).toContain(">7</span>");
    expect(employee({ unread: 128 })).toContain(">99+</span>");
  });

  it("is a dot where a number would not be readable", () => {
    expect(employee({ unread: 7, size: "sm" })).toContain("ava-badge-dot");
    expect(employee({ unread: 7, size: "sm" })).not.toContain(">7</span>");
  });

  it("stands still with reduced motion, and the ring stays", () => {
    const reduced = /@media \(prefers-reduced-motion: reduce\) \{([\s\S]*?)\n\}/.exec(avatarCss)?.[1] ?? "";
    expect(reduced).toMatch(/\.ava-working::after \{\s*animation: none;\s*\}/);
  });
});
