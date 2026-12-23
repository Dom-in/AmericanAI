import { memo, useId, type ReactNode } from "react";
import { CREAM, FACES, GROUNDS, INK, TRIMS } from "./palette";
import { robotTraits, type RobotTraits } from "./traits";

/** The box around the head, which places the eyes, mouth, antenna, sides and markings. */
interface Head {
  x: number;
  y: number;
  w: number;
  h: number;
  /** The head as one element, drawn and used as a clip. */
  shape: (fill?: string) => ReactNode;
}

const box = (x: number, y: number, w: number, h: number, rx: number): Head => ({
  x,
  y,
  w,
  h,
  shape: (fill) => <rect x={x} y={y} width={w} height={h} rx={rx} fill={fill} />,
});

// All drawn on a 64 x 64 field, seen from the front, like the RivoBot app icon.
const HEAD: Record<RobotTraits["head"], Head> = {
  square: box(12, 24, 40, 30, 10),
  round: { x: 14, y: 21, w: 36, h: 36, shape: (fill) => <circle cx={32} cy={39} r={18} fill={fill} /> },
  wide: box(8, 27, 48, 25, 10),
  tall: box(16, 20, 32, 36, 9),
  capsule: box(10, 25, 44, 28, 14),
  hex: {
    x: 11,
    y: 23,
    w: 42,
    h: 31,
    shape: (fill) => <path d="M21 25H43L51 38.5L43 52H21L13 38.5Z" fill={fill} stroke={fill} strokeWidth={4} strokeLinejoin="round" />,
  },
};

/** Where the eyes sit and how big they are, for a head. */
function eyeLine({ x, y, w, h }: Head, bold: boolean) {
  const r0 = Math.min(h * 0.16, w * 0.17);
  const r = r0 * (bold ? 1.2 : 1);
  const dx = Math.max(w * 0.24, r * 1.3);
  return { cx: x + w / 2, cy: y + h * 0.45, r, dx, mouth: y + h * 0.78 };
}

function Eyes({ kind, head, ink, face, bold }: { kind: RobotTraits["eyes"]; head: Head; ink: string; face: string; bold: boolean }) {
  const { cx, cy, r, dx, mouth } = eyeLine(head, bold);
  const both = (draw: (x: number) => ReactNode) => (
    <>
      {draw(cx - dx)}
      {draw(cx + dx)}
    </>
  );
  switch (kind) {
    case "dots":
      return both((x) => <circle cx={x} cy={cy} r={r} fill={ink} />);
    case "ovals":
      return both((x) => <ellipse cx={x} cy={cy} rx={r * 0.75} ry={r * 1.25} fill={ink} />);
    case "square":
      return both((x) => <rect x={x - r * 0.95} y={cy - r * 0.95} width={r * 1.9} height={r * 1.9} rx={r * 0.4} fill={ink} />);
    case "happy":
      return both((x) => <path d={`M${x - r} ${cy + r * 0.45}Q${x} ${cy - r * 1.35} ${x + r} ${cy + r * 0.45}`} fill="none" stroke={ink} strokeWidth={r * 0.75} strokeLinecap="round" />);
    case "visor":
      return (
        <>
          <rect x={cx - dx - r * 1.25} y={cy - r * 0.95} width={2 * dx + r * 2.5} height={r * 1.9} rx={r * 0.95} fill={ink} />
          {both((x) => <circle cx={x} cy={cy} r={r * 0.5} fill={face} />)}
        </>
      );
    case "cyclops": {
      // As big as the head allows: it must leave the mouth its room.
      const big = Math.min(r * 1.7, mouth - cy - 3.5);
      return (
        <>
          <circle cx={cx} cy={cy} r={big} fill={ink} />
          <circle cx={cx + big * 0.25} cy={cy - big * 0.25} r={big * 0.36} fill={face} />
        </>
      );
    }
  }
}

function mouth(kind: RobotTraits["mouth"], head: Head, ink: string, face: string): ReactNode {
  const { cx, mouth: y } = eyeLine(head, false);
  const half = head.w * 0.15;
  switch (kind) {
    case "none":
      return null;
    case "line":
      return <rect x={cx - half} y={y - 1.3} width={half * 2} height={2.6} rx={1.3} fill={ink} />;
    case "grille":
      return (
        <>
          <rect x={cx - half * 1.15} y={y - 2.8} width={half * 2.3} height={5.6} rx={2} fill={ink} />
          <path d={`M${cx - half * 0.38} ${y - 2.8}V${y + 2.8}M${cx + half * 0.38} ${y - 2.8}V${y + 2.8}`} stroke={face} strokeWidth={1.4} />
        </>
      );
    case "smile":
      return <path d={`M${cx - half} ${y - 1.8}Q${cx} ${y + 3.6} ${cx + half} ${y - 1.8}`} fill="none" stroke={ink} strokeWidth={2.4} strokeLinecap="round" />;
    case "o":
      return <circle cx={cx} cy={y} r={2.6} fill={ink} />;
  }
}

function marking(kind: RobotTraits["marking"], head: Head): ReactNode {
  const { cx, cy, r, dx } = eyeLine(head, false);
  switch (kind) {
    case "none":
      return null;
    case "cheeks":
      return [-1, 1].map((s) => <circle key={s} cx={cx + s * (dx + r * 0.7)} cy={cy + r + 3.8} r={head.w * 0.07} />);
    case "brow":
      return <rect x={cx - dx - r} y={cy - r - 4.6} width={2 * (dx + r)} height={2.4} rx={1.2} />;
    case "panel":
      return <rect x={cx - head.w * 0.17} y={head.y + 3} width={head.w * 0.34} height={3.6} rx={1.8} />;
  }
}

/** Ears, bolts, fins or headphones: drawn behind the head, so only the outer part shows. */
function sides(kind: RobotTraits["sides"], { x, y, w, h }: Head): ReactNode {
  const mid = y + h / 2;
  const both = (draw: (s: number, edge: number) => ReactNode) => [draw(-1, x), draw(1, x + w)];
  switch (kind) {
    case "none":
      return null;
    case "bolts":
      return both((s, e) => <circle key={s} cx={e - s * 0.5} cy={mid} r={4.2} />);
    case "ears":
      return both((s, e) => <rect key={s} x={s < 0 ? e - 5 : e - 2} y={mid - h * 0.2} width={7} height={h * 0.4} rx={2.6} />);
    case "fins":
      return both((s, e) => <path key={s} d={`M${e - s * 3} ${mid - 6}L${e + s * 7} ${mid - 13}L${e + s * 5} ${mid + 4}L${e - s * 3} ${mid + 6}Z`} />);
    case "phones":
      return (
        <>
          <path d={`M${x + 1} ${mid}C${x + 1} ${y - 12} ${x + w - 1} ${y - 12} ${x + w - 1} ${mid}`} fill="none" stroke="currentColor" strokeWidth={3.2} />
          {both((s, e) => <rect key={s} x={s < 0 ? e - 5.5 : e - 2.5} y={mid - h * 0.24} width={8} height={h * 0.48} rx={3.5} />)}
        </>
      );
  }
}

/** Stem in the face colour like the app icon, its light in the trim colour. */
function Antenna({ kind, top, face, light, bold }: { kind: RobotTraits["antenna"]; top: number; face: string; light: string; bold: boolean }) {
  const stem = { fill: "none", stroke: face, strokeWidth: bold ? 4.4 : 3.4, strokeLinecap: "round", strokeLinejoin: "round" } as const;
  switch (kind) {
    case "none":
      return null;
    case "dot":
      return (
        <>
          <path d={`M32 ${top + 6}V${top - 7}`} {...stem} />
          <circle cx={32} cy={top - 9} r={4.4} fill={light} />
        </>
      );
    case "double":
      return (
        <>
          <path d={`M26 ${top + 6}L23 ${top - 6}M38 ${top + 6}L41 ${top - 6}`} {...stem} />
          <circle cx={22.5} cy={top - 7.5} r={3.5} fill={light} />
          <circle cx={41.5} cy={top - 7.5} r={3.5} fill={light} />
        </>
      );
    case "bent":
      return (
        <>
          <path d={`M32 ${top + 6}V${top - 5}L39 ${top - 10}`} {...stem} />
          <circle cx={40.5} cy={top - 11} r={3.8} fill={light} />
        </>
      );
    case "coil":
      return (
        <>
          <path d={`M32 ${top + 6}V${top - 1}L36 ${top - 3}L28 ${top - 6}L36 ${top - 9}L32 ${top - 11}`} {...stem} strokeWidth={bold ? 3.6 : 2.6} />
          <circle cx={32} cy={top - 13} r={3.4} fill={light} />
        </>
      );
  }
}

/**
 * One robot of the team, drawn from an employee id. Only the picture: give it a name with
 * `EmployeeAvatar`. It is a plain `<svg>`, so it can also be nested in another drawing with
 * `x`, `y`, `width` and `height`. `bold` is for 16 and 20 px: bigger eyes, thicker lines, no mouth
 * or markings.
 */
export const Robot = memo(function Robot({ id, bold = false, ...place }: { id: string; bold?: boolean; x?: number; y?: number; width?: number; height?: number }) {
  const clip = useId().replace(/\W/g, "");
  const traits = robotTraits(id);
  const head = HEAD[traits.head];
  const { face } = FACES[traits.face];
  const trim = TRIMS[traits.trim];
  const ink = face === INK ? CREAM : INK;
  return (
    <svg className="ava-art" viewBox="0 0 64 64" aria-hidden focusable="false" {...place}>
      <clipPath id={`d${clip}`}>
        <circle cx={32} cy={32} r={32} />
      </clipPath>
      <clipPath id={`h${clip}`}>{head.shape()}</clipPath>
      <g clipPath={`url(#d${clip})`}>
        <path d="M0 0H64V64H0Z" fill={GROUNDS[traits.ground]} />
        <g fill={trim} color={trim}>
          {sides(traits.sides, head)}
        </g>
        <Antenna kind={traits.antenna} top={head.y} face={face} light={trim} bold={bold} />
        {head.shape(face)}
        {!bold && (
          <>
            <g clipPath={`url(#h${clip})`} fill={trim}>
              {marking(traits.marking, head)}
            </g>
            {mouth(traits.mouth, head, ink, face)}
          </>
        )}
        <Eyes kind={traits.eyes} head={head} ink={ink} face={face} bold={bold} />
      </g>
    </svg>
  );
});
