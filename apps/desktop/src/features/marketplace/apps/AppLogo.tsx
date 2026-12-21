/** An app's official logo where its owner allows that, or else a tile with its first letter. */
import { cx } from "@/components/ui";
import "../art.css";
import { logoOf, tileHue } from "./logos";

export function AppLogo({ id, name }: { id: string; name: string }) {
  const logo = logoOf(id);
  if (!logo) {
    return (
      <span className={cx("market-art", "market-tile", `market-hue-${tileHue(id)}`)} aria-hidden>
        {name.trim().charAt(0).toUpperCase()}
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
