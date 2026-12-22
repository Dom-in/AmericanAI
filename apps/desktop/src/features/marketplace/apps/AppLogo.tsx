/** An app's official logo where its owner allows that, or else a tile with an icon of what it does. */
import { cx } from "@/components/ui";
import type { AppCategory } from "@/lib/api-apps";
import "../art.css";
import { appGlyph } from "./glyphs";
import { logoOf, tileHue } from "./logos";

export function AppLogo({ id, name, category }: { id: string; name: string; category: AppCategory }) {
  const logo = logoOf(id);
  if (!logo) {
    const Glyph = appGlyph(id, category);
    return (
      <span className={cx("market-art", "market-tile", `market-hue-${tileHue(id)}`)} aria-hidden>
        <Glyph strokeWidth={1.7} />
      </span>
    );
  }
  // As an <img>, an SVG can neither run scripts nor load anything. No frame around it: owners ask for free space.
  if (logo.light === logo.dark) return <img className="market-art market-logo" src={logo.light} alt={name} draggable={false} />;
  return (
    <>
      <img className="market-art market-logo market-logo-light" src={logo.light} alt={name} draggable={false} />
      <img className="market-art market-logo market-logo-dark" src={logo.dark} alt={name} draggable={false} />
    </>
  );
}
