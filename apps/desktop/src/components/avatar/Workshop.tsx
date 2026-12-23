import { memo, useId, type ReactNode } from "react";
import { CREAM, FACES, GROUNDS, INK, TRIMS } from "./palette";
import { workshopTraits, type WorkshopTraits } from "./traits";

// On a 64 x 64 field. The wall is always 12 to 52 wide from y 30 down; the roof sits on it and
// says where the antenna stands.
const ROOF: Record<WorkshopTraits["roof"], { d: string; mast: [number, number] }> = {
  flat: { d: "M9 25H55V31H9Z", mast: [32, 25] },
  saw: { d: "M12 31V22L25 29V22L38 29V21L52 29V31Z", mast: [38, 21] },
  gable: { d: "M7 32L32 15L57 32Z", mast: [32, 16] },
  dome: { d: "M10 32A22 18 0 0 1 54 32Z", mast: [32, 15] },
};

function windows(kind: WorkshopTraits["window"]): ReactNode {
  switch (kind) {
    case "wide":
      return <rect x={17} y={35} width={30} height={9} rx={2} />;
    case "pair":
      return (
        <>
          <rect x={17} y={35} width={11} height={10} rx={2} />
          <rect x={36} y={35} width={11} height={10} rx={2} />
        </>
      );
    case "port":
      return <circle cx={32} cy={40} r={5.5} />;
    case "strip":
      return [16, 28, 40].map((x) => <rect key={x} x={x} y={36} width={8} height={8} rx={1.5} />);
  }
}

function door(kind: WorkshopTraits["door"], ink: string, wall: string): ReactNode {
  switch (kind) {
    case "roller":
      return (
        <>
          <rect x={23} y={49} width={18} height={15} fill={ink} />
          <path d="M23 53.5H41M23 58H41" stroke={wall} strokeWidth={1.4} />
        </>
      );
    case "plain":
      return <rect x={26} y={49} width={12} height={15} rx={1.5} fill={ink} />;
    case "arch":
      return <path d="M25 64V55A7 7 0 0 1 39 55V64Z" fill={ink} />;
  }
}

function Mast({ kind, at: [x, y], ink, light }: { kind: WorkshopTraits["mast"]; at: [number, number]; ink: string; light: string }) {
  const stem = { fill: "none", stroke: ink, strokeWidth: 3, strokeLinecap: "round" } as const;
  switch (kind) {
    case "dot":
      return (
        <>
          <path d={`M${x} ${y + 2}V${y - 5}`} {...stem} />
          <circle cx={x} cy={y - 7} r={3.6} fill={light} />
        </>
      );
    case "dish":
      return (
        <>
          <path d={`M${x} ${y + 2}V${y - 4}`} {...stem} />
          <path d={`M${x - 7} ${y - 10}Q${x} ${y} ${x + 7} ${y - 10}Z`} fill={ink} />
          <circle cx={x} cy={y - 9} r={2.2} fill={light} />
        </>
      );
    case "twin":
      return (
        <>
          <path d={`M${x - 4} ${y + 2}V${y - 5}M${x + 4} ${y + 2}V${y - 2}`} {...stem} />
          <circle cx={x - 4} cy={y - 7} r={3} fill={light} />
          <circle cx={x + 4} cy={y - 4} r={3} fill={light} />
        </>
      );
    case "beacon":
      return (
        <>
          <path d={`M${x} ${y + 2}V${y - 3}`} {...stem} />
          <rect x={x - 4.5} y={y - 10} width={9} height={7} rx={2.5} fill={light} />
        </>
      );
  }
}

/**
 * A company is a small workshop: where its robots work, with the light on and an antenna on the
 * roof. Square, so it is never taken for a person.
 */
export const Workshop = memo(function Workshop({ id, ...place }: { id: string; x?: number; y?: number; width?: number; height?: number }) {
  const clip = useId().replace(/\W/g, "");
  const traits = workshopTraits(id);
  const { face: wall } = FACES[traits.face];
  const light = TRIMS[traits.light];
  const ink = wall === INK ? CREAM : INK;
  const roof = ROOF[traits.roof];
  return (
    <svg className="ava-art" viewBox="0 0 64 64" aria-hidden focusable="false" {...place}>
      <clipPath id={`t${clip}`}>
        <rect width={64} height={64} rx={16} />
      </clipPath>
      <g clipPath={`url(#t${clip})`}>
        <path d="M0 0H64V64H0Z" fill={GROUNDS[traits.ground]} />
        <Mast kind={traits.mast} at={roof.mast} ink={ink} light={light} />
        <path d="M12 30H52V64H12Z" fill={wall} />
        <path d={roof.d} fill={ink} />
        {/* A frame first, so a light window still shows on a light wall. */}
        <g fill={ink} stroke={ink} strokeWidth={3} strokeLinejoin="round">
          {windows(traits.window)}
        </g>
        <g fill={light}>{windows(traits.window)}</g>
        {door(traits.door, ink, wall)}
      </g>
    </svg>
  );
});
