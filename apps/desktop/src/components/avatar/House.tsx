import { memo, useId, type ReactNode } from "react";
import { CREAM, GROUNDS, INK, PLUMAGE, TRIMS } from "./palette";
import { disc } from "./shapes";
import { houseTraits, type HouseTraits } from "./traits";

// Wall outline and roof, on a 64 x 64 field.
const ROOF: Record<HouseTraits["roof"], { wall: string; roof: string }> = {
  gable: { wall: "M15 28L32 13L49 28V64H15Z", roof: "M32 5L58 28L53 34L32 15.5L11 34L6 28Z" },
  arch: { wall: "M15 30A17 17 0 0 1 49 30V64H15Z", roof: "M8 33V30A24 24 0 0 1 56 30V33H48V30A16 16 0 0 0 16 30V33Z" },
  slant: { wall: "M15 27L49 15V64H15Z", roof: "M7 24L55 6L58 14L10 32Z" },
  twin: { wall: "M13 26L22.5 15L32 26L41.5 15L51 26V64H13Z", roof: "M22.5 8L32 19L41.5 8L58 27L53 32L41.5 18.5L32 30L22.5 18.5L11 32L6 27Z" },
};

function wall(kind: HouseTraits["wall"]): ReactNode {
  switch (kind) {
    case "plain":
      return null;
    case "boards":
      return <path d="M22 0H25V64H22ZM39 0H42V64H39Z" />;
    case "band":
      return <path d="M0 50H64V56H0Z" />;
    case "base":
      return <path d="M0 53H64V64H0Z" />;
  }
}

const DOOR: Record<HouseTraits["door"], string> = {
  round: disc(32, 37, 7.5),
  arch: "M25 46V36A7 7 0 0 1 39 36V46Z",
  pair: disc(32, 31, 4.5) + disc(32, 43, 4.5),
  diamond: "M32 27L41 37L32 47L23 37Z",
};

/** A company is a birdhouse: where its flock lives. Square, so it is never taken for a person. */
export const House = memo(function House({ id, ...box }: { id: string; x?: number; y?: number; width?: number; height?: number }) {
  const clip = useId().replace(/\W/g, "");
  const traits = houseTraits(id);
  const { body } = PLUMAGE[traits.plumage];
  const trim = TRIMS[traits.trim];
  const shape = ROOF[traits.roof];
  return (
    <svg className="ava-art" viewBox="0 0 64 64" aria-hidden focusable="false" {...box}>
      <clipPath id={`t${clip}`}>
        <rect width={64} height={64} rx={16} />
      </clipPath>
      <clipPath id={`w${clip}`}>
        <path d={shape.wall} />
      </clipPath>
      <g clipPath={`url(#t${clip})`}>
        <path d="M0 0H64V64H0Z" fill={GROUNDS[traits.ground]} />
        <path d={shape.wall} fill={body} />
        <g clipPath={`url(#w${clip})`} fill={trim}>
          {wall(traits.wall)}
        </g>
        <path d={shape.roof} fill={trim} />
        <path d={DOOR[traits.door]} fill={body === INK ? CREAM : INK} />
      </g>
    </svg>
  );
});
