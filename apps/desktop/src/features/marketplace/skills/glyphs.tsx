/**
 * AmericanAI's own skill icons, drawn for this app on a 24 by 24 grid: a soft solid shape
 * under a 1.7 line. One per category, and special ones for skills that deserve their own.
 * They are not taken from an icon library; keep new ones original too.
 */
import type { ReactNode } from "react";

/** The soft solid part. */
const Soft = ({ d }: { d: string }) => <path d={d} fill="currentColor" fillOpacity={0.32} stroke="none" />;
/** A small full-strength dot. */
const Dot = ({ x, y, r = 1.3 }: { x: number; y: number; r?: number }) => <circle cx={x} cy={y} r={r} fill="currentColor" stroke="none" />;
/** Lines. */
const L = ({ d }: { d: string }) => <path d={d} />;

const circle = (x: number, y: number, r: number) => `M${x - r} ${y}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0z`;
const box = (x: number, y: number, w: number, h: number, r = 1.5) =>
  `M${x + r} ${y}h${w - 2 * r}a${r} ${r} 0 0 1 ${r} ${r}v${h - 2 * r}a${r} ${r} 0 0 1 ${-r} ${r}h${-(w - 2 * r)}a${r} ${r} 0 0 1 ${-r} ${-r}v${-(h - 2 * r)}a${r} ${r} 0 0 1 ${r} ${-r}z`;

const PAGE = "M6 3.5h7.5L18 8v11a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 6 19z";

/** The order decides the colour (`market-hue-<n>` in art.css), so add new categories at the end. */
export const CATEGORY_GLYPH: Record<string, ReactNode> = {
  productivity: (<><Soft d={circle(7, 7.5, 3.5)} /><L d="M5.3 7.6l1.3 1.3 2.3-2.7M13 7.5h7.5M3.5 14h17M3.5 19h11" /></>),
  documents: (<><Soft d={PAGE} /><L d={PAGE} /><L d="M9 11.5h6M9 15.5h4" /></>),
  design: (<><Soft d={circle(9, 9, 5.5)} /><L d={circle(9, 9, 5.5)} /><L d={box(11, 11, 9.5, 9.5, 2)} /></>),
  research: (<><Soft d={circle(10.5, 10.5, 6.5)} /><L d={circle(10.5, 10.5, 6.5)} /><L d="M15.4 15.4l5.1 5.1M7.6 10.5a2.9 2.9 0 0 1 2.9-2.9" /></>),
  "data-analytics": (<><Soft d="M4 13h3.5v7H4zM10.2 10h3.5v10h-3.5zM16.5 6H20v14h-3.5z" /><L d="M3.5 20.5h17M4.5 9.5l5-4.5 4 2.5 6-4.5" /></>),
  automation: (<><Soft d={circle(12, 12, 3.4)} /><L d="M4.5 12a7.5 7.5 0 0 1 13-5.1l1.5 1.6M19.5 12a7.5 7.5 0 0 1-13 5.1L5 15.5M19.2 4.5v4.2H15M4.8 19.5v-4.2H9" /></>),
  coding: (<><Soft d={box(3, 4, 18, 16, 2.5)} /><L d="M8.5 8.5L5.5 12l3 3.5M15.5 8.5l3 3.5-3 3.5M13.2 7.5l-2.4 9" /></>),
  other: (<><Soft d={box(4, 4, 7, 7)} /><L d={box(4, 4, 7, 7)} /><L d={circle(16.5, 7.5, 3.5)} /><L d={box(13, 13, 7, 7)} /><L d="M7.5 13l3.7 7H3.8z" /></>),
  "marketing-sales": (<><Soft d="M4 9.5h4l8-5v14l-8-5H4z" /><L d="M4 9.5h4l8-5v14l-8-5H4zM6 13.5l1.5 6h2.5l-1.200-5.5M19 9.200a3.5 3.5 0 0 1 0 4.6" /></>),
  support: (<><Soft d={`${box(3, 12, 4, 6.5, 1.5)}${box(17, 12, 4, 6.5, 1.5)}`} /><L d="M4 12.5V11a8 8 0 0 1 16 0v1.5M20 18.5a4 4 0 0 1-4 2.5h-2.5" /><L d={box(3, 12, 4, 6.5, 1.5)} /><L d={box(17, 12, 4, 6.5, 1.5)} /></>),
  "business-admin": (<><Soft d={box(3, 7.5, 18, 12.5, 2)} /><L d={box(3, 7.5, 18, 12.5, 2)} /><L d="M8.5 7.5V5.5A1.5 1.5 0 0 1 10 4h4a1.5 1.5 0 0 1 1.5 1.5v2M3 13h6.5M14.5 13H21M9.5 11.800h5v2.6h-5z" /></>),
  education: (<><Soft d="M12 4.5l9.5 4.800L12 14 2.5 9.300z" /><L d="M12 4.5l9.5 4.800L12 14 2.5 9.300zM6.5 11.5v5c1.5 1.6 3.300 2.400 5.5 2.400s4-.8 5.5-2.400v-5M21.5 9.300v5.5" /></>),
  community: (<><Soft d={`${circle(8.5, 8, 3.2)}${circle(16.5, 9.2, 2.6)}`} /><L d={circle(8.5, 8, 3.2)} /><L d={circle(16.5, 9.2, 2.6)} /><L d="M2.5 19c.3-3.5 2.700-5.5 6-5.5s5.700 2 6 5.5M16.5 14.5c2.800 0 4.700 1.6 5 4.5" /></>),
};

export const ESSENTIALS_GLYPH: ReactNode = (<><Soft d="M3.5 9.5h17V19a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 19z" /><L d="M3.5 9.5L6 4h12l2.5 5.5V19a1.5 1.5 0 0 1-1.5 1.5H5A1.5 1.5 0 0 1 3.5 19zM3.5 9.5h17M9 14.8l2.2 2.2 3.9-4.2" /></>);

/** By skill id. A skill that is not here gets its category's icon. */
export const SKILL_GLYPH: Record<string, ReactNode> = {
  "acceptance-criteria": (<><Soft d={circle(12, 12, 8.5)} /><L d={circle(12, 12, 8.5)} /><L d={circle(12, 12, 4.4)} /><Dot x={12} y={12} r={1.6} /></>),
  "accessibility-review": (<><Soft d={circle(12, 12, 3.2)} /><L d="M2.8 12S6.2 5.8 12 5.8 21.2 12 21.2 12 17.8 18.2 12 18.2 2.8 12 2.8 12z" /><L d={circle(12, 12, 3.2)} /></>),
  "api-reference-writer": (<><Soft d={box(3, 4, 18, 16, 2.5)} /><L d="M9 8c-1.5 0-2 .6-2 1.8v.8c0 .8-.5 1.4-1.4 1.4.9 0 1.4.6 1.4 1.4v.8C7 15.4 7.5 16 9 16M15 8c1.5 0 2 .6 2 1.8v.8c0 .8.5 1.4 1.4 1.4-.9 0-1.4.6-1.4 1.4v.8c0 1.2-.5 1.8-2 1.8" /><Dot x={12} y={12} r={1.2} /></>),
  "brand-voice-guide": (<><Soft d={box(9, 3, 6, 11, 3)} /><L d={box(9, 3, 6, 11, 3)} /><L d="M5.8 11a6.2 6.2 0 0 0 12.4 0M12 17.2v3.3M8.8 20.5h6.4" /></>),
  "bug-report-triage": (<><Soft d="M7.5 11.5a4.5 4.5 0 0 1 9 0v4a4.5 4.5 0 0 1-9 0z" /><L d="M7.5 11.5a4.5 4.5 0 0 1 9 0v4a4.5 4.5 0 0 1-9 0zM12 11v9M9 7.6L7.2 4.5M15 7.6l1.8-3.1M7.5 13.5H3.8M16.5 13.5h3.7M8 17.5l-3 2M16 17.5l3 2" /></>),
  "ci-failure-triage": (<><Soft d={circle(17, 12, 4)} /><L d={circle(17, 12, 4)} /><L d="M3 12h3M9.5 12H13M15.6 10.6l2.8 2.8M18.4 10.6l-2.8 2.8" /><Dot x={7.7} y={12} r={1.8} /></>),
  "code-review-checklist": (<><Soft d={box(3.5, 3.5, 17, 17, 3)} /><L d="M8 6.8L5.8 9 8 11.2M11.8 6.8L14 9l-2.2 2.2M8.5 16l2.4 2.4 6.1-5.6" /></>),
  "community-announcement": (<><Soft d="M6 16v-5a6 6 0 0 1 12 0v5l1.5 2h-15z" /><L d="M6 16v-5a6 6 0 0 1 12 0v5l1.5 2h-15zM10 20.5a2 2 0 0 0 4 0M12 3v2" /></>),
  "competitor-page-summary": (<><Soft d={`${circle(7, 15.5, 3.5)}${circle(17, 15.5, 3.5)}`} /><L d={circle(7, 15.5, 3.5)} /><L d={circle(17, 15.5, 3.5)} /><L d="M4.2 13.5L6.5 6.2A1.5 1.5 0 0 1 8 5h1.5l.6 7.3M19.8 13.5l-2.3-7.3A1.5 1.5 0 0 0 16 5h-1.5l-.6 7.3M10.5 15.5h3" /></>),
  "concept-explainer": (<><Soft d="M12 3a6 6 0 0 0-3.6 10.8c.7.5 1.1 1.2 1.1 2v.7h5v-.7c0-.8.4-1.5 1.1-2A6 6 0 0 0 12 3z" /><L d="M12 3a6 6 0 0 0-3.6 10.8c.7.5 1.1 1.2 1.1 2v.7h5v-.7c0-.8.4-1.5 1.1-2A6 6 0 0 0 12 3zM9.5 19h5M10.5 21.5h3" /></>),
  "dashboard-review": (<><Soft d={box(3, 3.5, 8, 8, 1.5)} /><L d={box(3, 3.5, 8, 8, 1.5)} /><L d={box(13, 3.5, 8, 5, 1.5)} /><L d={box(13, 11, 8, 9.5, 1.5)} /><L d={box(3, 14, 8, 6.5, 1.5)} /><L d="M15.2 17.5l1.8-2.2 1.6 1.4 1-1.2" /></>),
  "data-quality-check": (<><Soft d="M4 6.2v11.6c0 1.5 2.7 2.7 6 2.7s6-1.2 6-2.7V6.2z" /><L d="M4 6.2c0-1.5 2.7-2.7 6-2.7s6 1.2 6 2.7-2.7 2.7-6 2.7-6-1.2-6-2.7zM4 6.2v11.6c0 1.5 2.7 2.7 6 2.7M16 6.2v4M4 12c0 1.5 2.7 2.7 6 2.7M13.5 17.3l2.3 2.3 4.7-5" /></>),
  "decision-record": (<><Soft d="M14.5 3.5h6v6zM3.5 3.5h6l-6 6z" /><L d="M12 20.5v-6.5L4.5 6.5M12 14l7.5-7.5M4 10V4h6M20 10V4h-6" /></>),
  "design-critique": (<><Soft d={circle(16.5, 16.5, 4.2)} /><L d="M16 9.5V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h4.5" /><L d={circle(16.5, 16.5, 4.2)} /><L d="M14.6 15.8h3.8M14.6 17.8h2.4M6.5 7h6M6.5 10.5h3" /></>),
  "dockerfile-review": (<><Soft d={box(3, 11, 18, 8.5, 1.5)} /><L d={box(3, 11, 18, 8.5, 1.5)} /><L d="M7.5 11v8.5M12 11v8.5M16.5 11v8.5" /><L d={box(7.5, 4.5, 9, 6.5, 1.2)} /><L d="M12 4.5V11" /></>),
  "email-draft": (<><Soft d={box(3, 5.5, 18, 13, 2)} /><L d={box(3, 5.5, 18, 13, 2)} /><L d="M3.8 7.2L12 13.5l8.2-6.3" /></>),
  "expense-receipts-summary": (<><Soft d={circle(17, 17, 4)} /><L d="M12 20.5H5V3.5l2 1.3 2-1.3 2 1.3 2-1.3 2 1.3 2-1.3V10" /><L d={circle(17, 17, 4)} /><L d="M8 8.5h6M8 12h4M8 15.5h2.5M15.6 17h2.8M17 15.6v2.8" /></>),
  "handover-note": (<><Soft d={box(3, 4, 8, 16, 1.5)} /><L d="M11 8V5.5A1.5 1.5 0 0 0 9.5 4h-5A1.5 1.5 0 0 0 3 5.5v13A1.5 1.5 0 0 0 4.5 20h5a1.5 1.5 0 0 0 1.5-1.5V16M8 12h12.5M16.5 8l4 4-4 4" /></>),
  "help-article-writer": (<><Soft d={circle(12, 12, 8.5)} /><L d={circle(12, 12, 8.5)} /><L d="M9.6 9.6a2.5 2.5 0 1 1 3.5 2.3c-.7.3-1.1.8-1.1 1.5v.6" /><Dot x={12} y={16.6} /></>),
  "incident-postmortem": (<><Soft d="M12 3.5l9 16.5H3z" /><L d="M2.5 14h4.3l2.2-5 3.4 9 2.7-6 1 2h5.4" /></>),
  "issue-to-plan": (<><Soft d={circle(5.5, 12, 2.7)} /><L d={circle(5.5, 12, 2.7)} /><L d="M8.2 12H13M10.5 12V7a1.5 1.5 0 0 1 1.5-1.5h1M10.5 12v5a1.5 1.5 0 0 0 1.5 1.5h1M16 5.5h4.5M16 12h4.5M16 18.5h4.5" /></>),
  "job-description-writer": (<><Soft d={box(3, 5, 18, 14, 2)} /><L d={box(3, 5, 18, 14, 2)} /><L d={circle(8.5, 10.3, 2)} /><L d="M5.5 15.8c.4-1.5 1.6-2.4 3-2.4s2.6.9 3 2.4M14 10h4M14 13.5h3" /></>),
  "large-workspace-navigation": (<><Soft d="M15.8 8.2l-2.1 5.5-5.5 2.1 2.1-5.5z" /><L d={circle(12, 12, 8.8)} /><L d="M15.8 8.2l-2.1 5.5-5.5 2.1 2.1-5.5z" /></>),
  "lesson-plan": (<><Soft d={box(3, 4, 18, 12, 1.5)} /><L d={box(3, 4, 18, 12, 1.5)} /><L d="M8.5 20.5l2-4.5M15.5 20.5l-2-4.5M6.5 8h6M6.5 11.5h9" /></>),
  "lua-resource-review": (<><Soft d="M7.5 7h9a5 5 0 0 1 4.9 5.9l-.6 3.2a2.3 2.3 0 0 1-4 1.1L15 15H9l-1.8 2.2a2.3 2.3 0 0 1-4-1.1l-.6-3.2A5 5 0 0 1 7.5 7z" /><L d="M7.5 7h9a5 5 0 0 1 4.9 5.9l-.6 3.2a2.3 2.3 0 0 1-4 1.1L15 15H9l-1.8 2.2a2.3 2.3 0 0 1-4-1.1l-.6-3.2A5 5 0 0 1 7.5 7zM8.3 9.5v3M6.8 11h3" /><Dot x={15.7} y={11} /></>),
  "meeting-actions": (<><Soft d="M3 5.5A1.5 1.5 0 0 1 4.5 4h9A1.5 1.5 0 0 1 15 5.5v6a1.5 1.5 0 0 1-1.5 1.5H7.5L4.5 15.5V13A1.5 1.5 0 0 1 3 11.5z" /><L d="M3 5.5A1.5 1.5 0 0 1 4.5 4h9A1.5 1.5 0 0 1 15 5.5v6a1.5 1.5 0 0 1-1.5 1.5H7.5L4.5 15.5V13A1.5 1.5 0 0 1 3 11.5zM18 9h1.5A1.5 1.5 0 0 1 21 10.5v5a1.5 1.5 0 0 1-1.5 1.5v2.5L16.5 17h-5M6.5 8.5l1.7 1.7 3.3-3.4" /></>),
  "meeting-agenda": (<><Soft d={box(4.5, 4.5, 15, 16, 2)} /><L d={box(4.5, 4.5, 15, 16, 2)} /><L d="M9 6V3.5h6V6M11 10h5M11 14h5M11 18h3" /><Dot x={8} y={10} r={1} /><Dot x={8} y={14} r={1} /><Dot x={8} y={18} r={1} /></>),
  "new-hire-onboarding": (<><Soft d="M6 4h11l-2.5 3.5L17 11H6z" /><L d="M6 21V4h11l-2.5 3.5L17 11H6M3.5 21h7" /></>),
  "newsletter-issue": (<><Soft d={box(3, 4.5, 14, 15, 1.5)} /><L d={box(3, 4.5, 14, 15, 1.5)} /><L d="M17 8.5h3v9.5a1.5 1.5 0 0 1-3 0M6 8.5h8M6 12h3.5M6 15.5h8" /><L d={box(11.5, 11, 2.5, 2, 0.4)} /></>),
  "privacy-policy-summary": (<><Soft d="M12 3l7.5 3v5.5c0 4.5-3.2 8-7.5 9.5-4.3-1.5-7.5-5-7.5-9.5V6z" /><L d="M12 3l7.5 3v5.5c0 4.5-3.2 8-7.5 9.5-4.3-1.5-7.5-5-7.5-9.5V6zM9 10.5h6M9 14h4" /></>),
  "project-plan": (<><Soft d={`${box(4, 4.5, 9, 3.6, 1.2)}${box(8, 10.2, 9, 3.6, 1.2)}${box(12, 15.9, 8.5, 3.6, 1.2)}`} /><L d={box(4, 4.5, 9, 3.6, 1.2)} /><L d={box(8, 10.2, 9, 3.6, 1.2)} /><L d={box(12, 15.9, 8.5, 3.6, 1.2)} /></>),
  "pull-request-description": (<><Soft d={`${circle(6, 5.7, 2.5)}${circle(6, 18.3, 2.5)}${circle(18, 18.3, 2.5)}`} /><L d={circle(6, 5.7, 2.5)} /><L d={circle(6, 18.3, 2.5)} /><L d={circle(18, 18.3, 2.5)} /><L d="M6 8.2v7.6M18 15.8V8.5A2.5 2.5 0 0 0 15.5 6H11M13.5 3.3L10.8 6l2.7 2.7" /></>),
  "rebase-conflict-resolution": (<><Soft d={circle(12, 12, 3.6)} /><L d="M3.5 6h3c5 0 6 12 11 12h3M3.5 18h3c5 0 6-12 11-12h3M18 3.5L20.5 6 18 8.5M18 15.5l2.5 2.5-2.5 2.5" /></>),
  "refactor-plan": (<><Soft d={box(3.5, 3.5, 7, 7)} /><L d={box(3.5, 3.5, 7, 7)} /><L d={box(13.5, 13.5, 7, 7)} /><L d="M14 7h3a2 2 0 0 1 2 2v1.5M10 17H7a2 2 0 0 1-2-2v-1.5" /></>),
  "release-notes": (<><Soft d="M3.5 5A1.5 1.5 0 0 1 5 3.5h6.5l9 9-8 8-9-9z" /><L d="M3.5 5A1.5 1.5 0 0 1 5 3.5h6.5l9 9-8 8-9-9z" /><Dot x={7.8} y={7.8} r={1.5} /></>),
  "research-with-citations": (<><Soft d="M3.5 7h6.5v6.5H3.5zM14 7h6.5v6.5H14z" /><L d="M10 7H3.5v6.5H10zM10 13.5c0 2.5-1.5 4-4 4.5M20.5 7H14v6.5h6.5zM20.5 13.5c0 2.5-1.5 4-4 4.5" /></>),
  "reverse-engineering-report": (<><Soft d="M12 3l8.5 4.5L12 12 3.5 7.5z" /><L d="M12 3l8.5 4.5L12 12 3.5 7.5zM3.5 12l8.5 4.5 8.5-4.5M3.5 16.5L12 21l8.5-4.5" /></>),
  runbook: (<><Soft d="M12 6.5C10 5 7 4.5 3.5 4.5v13c3.5 0 6.5.5 8.5 2z" /><L d="M12 6.5C10 5 7 4.5 3.5 4.5v13c3.5 0 6.5.5 8.5 2 2-1.5 5-2 8.5-2v-13C17 4.5 14 5 12 6.5zM12 6.5v13" /></>),
  "rust-clippy-and-fmt": (<><Soft d="M17 3l1.3 3.2L21.5 7.5l-3.2 1.3L17 12l-1.3-3.2L12.5 7.5l3.2-1.3z" /><L d="M3.5 5h6M3.5 10h6M6.5 15h14M6.5 20h9M17 3l1.3 3.2L21.5 7.5l-3.2 1.3L17 12l-1.3-3.2L12.5 7.5l3.2-1.3z" /></>),
  "scheduled-job-check": (<><Soft d={box(3.5, 5, 13, 12, 2)} /><L d="M16.5 10V7a2 2 0 0 0-2-2h-9a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h5M7 3v4M13 3v4M3.5 9.5h13" /><L d={circle(17.5, 17.5, 4)} /><L d="M17.5 15.6v2l1.3 1" /></>),
  "server-rules-writer": (<><Soft d="M12.2 4.8l-3.5 3.5 6 6 3.5-3.5z" /><L d="M12.2 4.8l-3.5 3.5 6 6 3.5-3.5zM11.7 11.3L4.5 18.5M12 20.5h8.5" /></>),
  "slow-query-review": (<><Soft d={circle(17, 17, 4)} /><L d="M4 6.2c0-1.5 2.7-2.7 6-2.7s6 1.2 6 2.7-2.7 2.7-6 2.7-6-1.2-6-2.7zM4 6.2v11.6c0 1.5 2.7 2.7 6 2.7h1M16 6.2v4M4 12c0 1.5 2.7 2.7 6 2.7" /><L d={circle(17, 17, 4)} /><L d="M17 15v2l1.4 1.2" /></>),
  "social-post-drafts": (<><Soft d="M4 5.5A1.5 1.5 0 0 1 5.5 4h13A1.5 1.5 0 0 1 20 5.5v9a1.5 1.5 0 0 1-1.5 1.5H10l-4 4v-4h-.5A1.5 1.5 0 0 1 4 14.5z" /><L d="M4 5.5A1.5 1.5 0 0 1 5.5 4h13A1.5 1.5 0 0 1 20 5.5v9a1.5 1.5 0 0 1-1.5 1.5H10l-4 4v-4h-.5A1.5 1.5 0 0 1 4 14.5z" /><L d="M12 13l-2.6-2.5a1.6 1.6 0 0 1 2.6-1.9 1.6 1.6 0 0 1 2.6 1.9z" /></>),
  "spend-usage-audit": (<><Soft d="M5 3.5h14v17l-2.3-1.7-2.4 1.7-2.3-1.7-2.3 1.7-2.4-1.7L5 20.5z" /><L d="M5 3.5h14v17l-2.3-1.7-2.4 1.7-2.3-1.7-2.3 1.7-2.4-1.7L5 20.5zM8.5 8h7M8.5 12h4M15.3 12h.2" /></>),
  "task-priority-sort": (<><Soft d="M3.5 5h11v3h-11z" /><L d="M3.5 5h11v3h-11zM3.5 11.5h8M3.5 15.5h5.5M3.5 19.5h3M18.5 5v14.5M15.5 16.5l3 3 3-3" /></>),
  "test-plan": (<><Soft d="M8 13.5h8l3 5.2a1.2 1.2 0 0 1-1 1.8H6a1.2 1.2 0 0 1-1-1.8z" /><L d="M9.5 3.5v6.8L5 18.7a1.2 1.2 0 0 0 1 1.8h12a1.2 1.2 0 0 0 1-1.8l-4.5-8.4V3.5M8 3.5h8M8 13.5h8" /></>),
  "token-frugal-working": (<><Soft d="M3.5 16a8.5 8.5 0 0 1 17 0z" /><L d="M5 19a8.5 8.5 0 1 1 14 0M12 14.5L8 9.8M5 19h2M17 19h2" /><Dot x={12} y={14.5} r={1.7} /></>),
  "ui-copy-review": (<><Soft d={box(3, 4, 12, 13, 2)} /><L d="M5.5 8V6.5h7V8M9 6.5v8M7.5 14.5h3M18.5 5v14M16.5 4c1.2 0 2 .4 2 1.2 0-.8.8-1.2 2-1.2M16.5 20c1.2 0 2-.4 2-1.2 0 .8.8 1.2 2 1.2" /></>),
  "vendor-comparison": (<><Soft d="M2.8 13.5h6.4a3.2 3.2 0 0 1-6.4 0zM14.8 13.5h6.4a3.2 3.2 0 0 1-6.4 0z" /><L d="M12 3.5v17M8 20.5h8M6 6.5h12M6 6.5l-3.2 7h6.4zM18 6.5l-3.2 7h6.4zM2.8 13.5a3.2 3.2 0 0 0 6.4 0M14.8 13.5a3.2 3.2 0 0 0 6.4 0" /></>),
  "weekly-report": (<><Soft d={box(3.5, 5, 17, 15.5, 2)} /><L d={box(3.5, 5, 17, 15.5, 2)} /><L d="M8 3v4M16 3v4M8 17v-3M12 17v-6M16 17v-4.5" /></>),
  "working-in-americanai": (<><Soft d="M5.5 10L12 4l6.5 6v9.5h-13z" /><L d="M3.5 11.5L12 3.7l8.5 7.8M5.5 10v9.5h13V10M12 16.8v1" /><L d={circle(12, 12, 2.2)} /></>),
};
