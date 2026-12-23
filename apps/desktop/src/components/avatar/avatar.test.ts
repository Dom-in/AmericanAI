import { createElement, type ComponentProps } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import css from "@/styles/tokens.css?raw";
import avatarCss from "./avatar.css?raw";
import { Avatar } from "@/components/work";
import { AvatarStack, CompanyAvatar, EmployeeAvatar, GroupAvatar, Robot, Workshop } from "./index";
import { FACES, GROUNDS, TRIMS } from "./palette";
import { robotTraits, workshopTraits } from "./traits";

const ids = Array.from({ length: 200 }, (_, i) => `employee-${i}`);
const robot = (id: string) => renderToStaticMarkup(createElement(Robot, { id }));
const employee = (props: Partial<ComponentProps<typeof EmployeeAvatar>> = {}) => renderToStaticMarkup(createElement(EmployeeAvatar, { id: "e1", name: "Ada", ...props }));
/** The text a screen reader gets: everything outside aria-hidden parts. */
const spoken = (html: string) => /<span class="sr-only">([^<]*)<\/span>/.exec(html)?.[1] ?? "";

describe("the same id", () => {
  it("gives the same picture every time", () => {
    for (const id of ids.slice(0, 20)) expect(robot(id)).toBe(robot(id));
    expect(renderToStaticMarkup(createElement(Workshop, { id: "c1" }))).toBe(renderToStaticMarkup(createElement(Workshop, { id: "c1" })));
  });

  // Pinned on purpose. If this fails, every employee the owner already knows has changed face:
  // reordering or extending a trait list does that. A new kind of look goes in a new trait, with its own hash.
  it("gives the same traits in every version", () => {
    expect([robotTraits("employee-1"), robotTraits("0193a7c2-5b1e-7c44-9f0d-2b6a1e8d4c11"), workshopTraits("company-1")]).toMatchInlineSnapshot(`
      [
        {
          "antenna": "coil",
          "eyes": "dots",
          "face": "cream",
          "ground": "olive",
          "head": "capsule",
          "marking": "cheeks",
          "mouth": "line",
          "sides": "phones",
          "trim": "ink",
        },
        {
          "antenna": "dot",
          "eyes": "visor",
          "face": "blush",
          "ground": "slate",
          "head": "capsule",
          "marking": "none",
          "mouth": "smile",
          "sides": "bolts",
          "trim": "lilac",
        },
        {
          "door": "plain",
          "face": "cream",
          "ground": "violet",
          "light": "lemon",
          "mast": "dish",
          "roof": "gable",
          "window": "strip",
        },
      ]
    `);
  });
});

describe("different ids", () => {
  it("give 200 employees 200 different robots", () => {
    const looks = new Set(ids.map((id) => JSON.stringify(robotTraits(id))));
    expect(looks.size).toBe(200);
  });

  it("use every shape and colour, none of them much too often", () => {
    const all = ids.map(robotTraits);
    for (const trait of ["ground", "face", "trim", "head", "antenna", "eyes", "mouth", "sides", "marking"] as const) {
      const counts = new Map<string, number>();
      for (const t of all) counts.set(t[trait], (counts.get(t[trait]) ?? 0) + 1);
      const expected = { ground: 10, face: 7, trim: 5, head: 6, antenna: 5, eyes: 6, mouth: 5, sides: 5, marking: 4 }[trait];
      expect(counts.size, trait).toBe(expected);
      expect(Math.max(...counts.values()), trait).toBeLessThan((200 / expected) * 1.8);
    }
  });

  it("give every workshop a lit window, never an ink one", () => {
    for (let i = 0; i < 200; i++) expect(workshopTraits(`company-${i}`).light).not.toBe("ink");
  });

  it("tell 50 employees apart by what still shows at 20px: ground, face, head and eyes", () => {
    for (const start of [0, 50, 100, 150]) {
      const seen = new Set(ids.slice(start, start + 50).map((id) => { const t = robotTraits(id); return `${t.ground}/${t.face}/${t.head}/${t.eyes}`; }));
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

  it("show the robot at 3:1 on its ground, and its antenna light and ears at 2.5:1", () => {
    for (const ground of Object.values(GROUNDS)) {
      for (const [name, { face }] of Object.entries(FACES)) expect(contrast(face, ground), name).toBeGreaterThanOrEqual(3);
      for (const [name, trim] of Object.entries(TRIMS)) expect(contrast(trim, ground), name).toBeGreaterThanOrEqual(2.5);
    }
  });

  it("stay clear of the status colours and of the owner's orange", () => {
    // Both the clay of today and the brighter orange planned for the owner's messages.
    const orange = [...css.matchAll(/data-accent="clay"\][^{]*\{[^}]*?--accent:\s*(#[0-9a-fA-F]{6})/g)].map((m) => m[1]!);
    expect(orange).toHaveLength(2);
    const reserved = [...tokens("--ok", "--warn", "--danger", "--info"), ...orange, "#f08a24", "#e0641a"];
    expect(reserved).toHaveLength(12);
    const ours = [...Object.values(GROUNDS), ...Object.values(FACES).map((p) => p.face), ...Object.values(TRIMS)];
    for (const mine of ours) for (const theirs of reserved) expect(distance(mine, theirs), `${mine} near ${theirs}`).toBeGreaterThan(0.1);
  });

  it("never give a robot trim of its own face colour", () => {
    for (const { face, trims } of Object.values(FACES)) for (const trim of trims) expect(distance(TRIMS[trim], face), `${trim} on ${face}`).toBeGreaterThan(0.06);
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
    expect(robot("e1")).toMatch(/^<svg[^>]*aria-hidden="true"/);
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
