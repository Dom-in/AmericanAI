/** The RivoBot mark: a robot face on a rounded square, the same drawing as the app icon (app-icon.svg). */
export function Monogram({ size = 18 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 1024 1024" aria-hidden focusable="false">
      <rect x="64" y="64" width="896" height="896" rx="200" fill="#12324a" />
      <rect x="482" y="236" width="60" height="120" rx="30" fill="#ffffff" />
      <circle cx="512" cy="220" r="62" fill="#ff8a3d" />
      <rect x="212" y="336" width="600" height="440" rx="150" fill="#ffffff" />
      <circle cx="398" cy="548" r="84" fill="#12324a" />
      <circle cx="626" cy="548" r="84" fill="#12324a" />
    </svg>
  );
}

export function Wordmark() {
  return (
    <span className="wordmark" aria-label="RivoBot">
      Rivo<span className="wordmark-strong">Bot</span>
    </span>
  );
}
