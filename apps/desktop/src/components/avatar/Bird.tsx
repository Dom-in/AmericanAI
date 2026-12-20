import { memo, useId, type ReactNode } from "react";
import { CREAM, GROUNDS, INK, PLUMAGE, TRIMS } from "./palette";
import { disc } from "./shapes";
import { birdTraits, type BirdTraits } from "./traits";

/** Head centre and radius, which place the eye, beak, crest and markings, and the outline. */
interface Body {
  x: number;
  y: number;
  r: number;
  d: string;
}

// All drawn on a 64 x 64 field, looking right: towards the name and the words beside the avatar.
const BODY: Record<BirdTraits["body"], Body> = {
  finch: { x: 28, y: 31, r: 15, d: "M13 31C13 49 3 52 3 66H50C50 54 43 48 43 31A15 15 0 0 0 13 31Z" },
  heron: { x: 31, y: 22, r: 10.5, d: "M20.5 22C20.5 40 25 44 11 66H45C46 50 38 42 41.5 22A10.5 10.5 0 0 0 20.5 22Z" },
  robin: { x: 26, y: 35, r: 20, d: "M6 35C6 50 2 56 2 66H54C52 56 46 50 46 35A20 20 0 0 0 6 35Z" },
  gull: { x: 28, y: 26, r: 13, d: "M15 26C15 41 20 46 2 66H56C54 48 36 46 41 26A13 13 0 0 0 15 26Z" },
  parrot: { x: 28, y: 28, r: 15, d: "M13 30C13 8 43 8 43 30C43 46 50 54 50 66H4C4 52 13 46 13 30Z" },
  swan: { x: 35, y: 20, r: 9.5, d: "M25.5 20C25.5 31 32 32 26 41C21 48 8 46 2 66H54C59 48 47 36 44.5 20A9.5 9.5 0 0 0 25.5 20Z" },
  eagle: { x: 28, y: 30, r: 15, d: "M12 32C11 18 22 13 34 16L44 20C45 30 41 38 45 46C49 53 54 58 54 66H2C2 52 13 47 12 32Z" },
};

// Beaks start at the front of the head (0, 0) and may reach 18 units further.
const BEAK: Record<BirdTraits["beak"], string> = {
  cone: "M-4-5L11 1L-4 6Z",
  needle: "M-4-3.5L18 2L-4 4.5Z",
  hook: "M-5-7C8-8 13 0 8 10C6 4.5 2 4.5-5 5.5Z",
  spoon: "M-4-4C3-3 6 0 12-.5Q17 3.5 11.5 5.5L-4 5.5Z",
  toucan: "M-5-8C9-11 18-3 15.5 7C10 3 4 6.5-5 6.5Z",
  sickle: "M-4-4.5C7-5 15 1 16 11C10 5 4 4-4 4Z",
};

// Crests sit on the top of the head (0, 0), drawn for a radius of 15 and scaled to the bird.
// `line` is the stroke width of a crest drawn as feather lines; the others are filled.
const CREST: Record<BirdTraits["crest"], { d: string; line?: number } | null> = {
  none: null,
  swept: { d: "M7 3L-4-4L-20-8L-11 9Z" },
  crown: { d: "M-10 6L-11-8L-4-2L0-12L4-2L11-8L9 6Z" },
  curl: { d: "M0 4C-2-5 1-9 7-9", line: 3.4 },
  puff: { d: disc(-7, 1, 6) + disc(1, -2, 7) + disc(8.5, 2, 5) },
  comb: { d: "M12 5C10-8-2-9-8-5C-18-1-20 12-17 22L-8 20Z" },
  plumes: { d: "M2 2C-6-2-14-4-22-1M-4 5C-11 3-17 4-23 9", line: 3.6 },
};

function marking(kind: BirdTraits["marking"], { x, y, r }: Body): ReactNode {
  switch (kind) {
    case "none":
      return null;
    case "cheek":
      return <circle cx={x + r * 0.15} cy={y + r * 0.55} r={r * 0.32} />;
    case "bib":
      return <circle cx={x + r * 1.1} cy={y + r * 2.3} r={r * 1.45} />;
    case "cap":
      return <path d={`M0 0H64V${y - r * 0.4}H0Z`} />;
    case "stripe":
      return <path d={`M${x + r * 0.5} ${y - 1}L${x - r * 1.3} ${y - r * 0.2}V${y + r * 0.4}Z`} />;
    case "collar":
      return <path d={`M0 ${y + r * 1.35}Q32 ${y + r * 1.85} 64 ${y + r * 1.15}V${y + r * 1.6}Q32 ${y + r * 2.3} 0 ${y + r * 1.8}Z`} />;
    case "speckles":
      return [-0.5, 0.1, 0.7].flatMap((dx, i) =>
        [1.45, 1.95].map((dy) => <circle key={`${dx}-${dy}`} cx={x + r * dx - (dy > 1.5 ? r * 0.3 : 0)} cy={y + r * dy + i} r={r * 0.13} />),
      );
  }
}

function Eye({ kind, body, over, bold }: { kind: BirdTraits["eye"]; body: Body; over: string; bold: boolean }) {
  const cx = body.x + body.r * 0.42;
  const cy = body.y - 1;
  const r = (body.r < 12 ? 2.6 : 3.2) * (bold ? 1.35 : 1);
  const ink = over === INK ? CREAM : INK;
  if (kind === "smile")
    return <path d={`M${cx - r * 1.3} ${cy + r * 0.5}Q${cx} ${cy - r * 1.5} ${cx + r * 1.3} ${cy + r * 0.5}`} fill="none" stroke={ink} strokeWidth={r * 0.8} strokeLinecap="round" />;
  return (
    <>
      {kind === "ring" && <circle cx={cx} cy={cy} r={r * 1.65} fill={over === INK ? CREAM : INK} />}
      {kind === "ring" && <circle cx={cx} cy={cy} r={r * 1.05} fill={over === INK ? INK : CREAM} />}
      <circle cx={cx} cy={cy} r={kind === "ring" ? r * 0.55 : r} fill={ink} />
    </>
  );
}

/**
 * One member of the flock, drawn from an employee id. Only the picture: give it a name with
 * `EmployeeAvatar`. It is a plain `<svg>`, so it can also be nested in another drawing with
 * `x`, `y`, `width` and `height`.
 */
export const Bird = memo(function Bird({ id, bold = false, ...box }: { id: string; bold?: boolean; x?: number; y?: number; width?: number; height?: number }) {
  const clip = useId().replace(/\W/g, "");
  const traits = birdTraits(id);
  const body = BODY[traits.body];
  const { body: plumage } = PLUMAGE[traits.plumage];
  const trim = TRIMS[traits.trim];
  const crest = CREST[traits.crest];
  return (
    <svg className="ava-art" viewBox="0 0 64 64" aria-hidden focusable="false" {...box}>
      <clipPath id={`d${clip}`}>
        <circle cx={32} cy={32} r={32} />
      </clipPath>
      <clipPath id={`b${clip}`}>
        <path d={body.d} />
      </clipPath>
      <g clipPath={`url(#d${clip})`}>
        <path d="M0 0H64V64H0Z" fill={GROUNDS[traits.ground]} />
        {crest && (
          <path
            d={crest.d}
            fill={crest.line ? "none" : trim}
            stroke={crest.line ? trim : "none"}
            strokeWidth={crest.line}
            strokeLinecap="round"
            transform={`translate(${body.x} ${body.y - body.r}) scale(${body.r / 15})`}
          />
        )}
        <path d={BEAK[traits.beak]} fill={trim} transform={`translate(${body.x + body.r} ${body.y + 1})`} />
        <path d={body.d} fill={plumage} />
        <g clipPath={`url(#b${clip})`} fill={trim}>
          {marking(traits.marking, body)}
        </g>
        <Eye kind={traits.eye} body={body} over={plumage} bold={bold} />
      </g>
    </svg>
  );
});
