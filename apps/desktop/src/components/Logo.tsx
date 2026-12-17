/** The AmericanAI monogram: a chevron "A" with a second "A" nested inside it. */
export function Monogram({ size = 18 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden focusable="false">
      <rect x="64" y="64" width="896" height="896" rx="200" fill="#11254d" />
      <path d="M250 742 L512 250 L774 742" fill="none" stroke="#ffffff" strokeWidth="92" strokeMiterlimit="8" />
      <path d="M402 742 L512 536 L622 742" fill="none" stroke="#e5484d" strokeWidth="76" strokeMiterlimit="8" />
    </svg>
  );
}

export function Wordmark() {
  return (
    <span className="wordmark" aria-label="AmericanAI">
      American<span className="wordmark-strong">AI</span>
    </span>
  );
}
