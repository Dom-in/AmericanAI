/** A skill's picture: our own glyph on its category's colour. */
import type { ReactNode } from "react";
import { cx } from "@/components/ui";
import "../art.css";
import type { MarketItem } from "./api";
import { CATEGORY_GLYPH, ESSENTIALS_GLYPH, SKILL_GLYPH } from "./glyphs";

/** Special icons are for AmericanAI's own skills; a listing cannot borrow one by using the same id. */
export function glyphOf(item: Pick<MarketItem, "skill" | "category" | "official" | "impersonation">): ReactNode {
  const own = item.official && !item.impersonation && item.skill && Object.hasOwn(SKILL_GLYPH, item.skill) ? SKILL_GLYPH[item.skill] : undefined;
  return own ?? CATEGORY_GLYPH[categoryOf(item)];
}

const categoryOf = (item: Pick<MarketItem, "category">): string => (Object.hasOwn(CATEGORY_GLYPH, item.category) ? item.category : "other");

export function SkillIcon({ item }: { item: MarketItem }) {
  return <GlyphTile hue={Object.keys(CATEGORY_GLYPH).indexOf(categoryOf(item))}>{glyphOf(item)}</GlyphTile>;
}

export function EssentialsIcon() {
  return <GlyphTile hue={0}>{ESSENTIALS_GLYPH}</GlyphTile>;
}

function GlyphTile({ hue, children }: { hue: number; children: ReactNode }) {
  return (
    <span className={cx("market-art", "market-tile", `market-hue-${hue}`)} aria-hidden>
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7} strokeLinecap="round" strokeLinejoin="round" focusable="false">
        {children}
      </svg>
    </span>
  );
}
