/** Skill icons: own glyphs per category and for our own skills, never lent to a listing. */
import { describe, expect, it } from "vitest";
import artCss from "../art.css?raw";
import { CATEGORY_GLYPH, SKILL_GLYPH } from "./glyphs";
import { SKILL_CATEGORIES } from "./logic";
import { glyphOf } from "./SkillIcon";

const ours = { skill: "email-draft", category: "documents", official: true, impersonation: false };

describe("skill icons", () => {
  it("every category has one, with a colour", () => {
    for (const c of SKILL_CATEGORIES) expect(CATEGORY_GLYPH, c).toHaveProperty(c);
    Object.keys(CATEGORY_GLYPH).forEach((c, i) => expect(artCss, c).toContain(`.market-hue-${i} {`));
  });

  it("special icons are for our own skills only", () => {
    expect(glyphOf(ours)).toBe(SKILL_GLYPH["email-draft"]);
    expect(glyphOf({ ...ours, official: false })).toBe(CATEGORY_GLYPH.documents);
    expect(glyphOf({ ...ours, impersonation: true })).toBe(CATEGORY_GLYPH.documents);
  });

  it("falls back to the category, then to the general icon", () => {
    expect(glyphOf({ ...ours, skill: "something-new" })).toBe(CATEGORY_GLYPH.documents);
    expect(glyphOf({ ...ours, skill: "constructor", category: "made-up" })).toBe(CATEGORY_GLYPH.other);
  });
});
