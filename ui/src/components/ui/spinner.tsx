/** A small activity ring: a faint track and a bright arc turning on it, the way macOS shows work under way.
 *  It takes the text colour; with reduced motion it holds still. */
export function Spinner({ size = 13, stroke = 1.6, className }: { size?: number; stroke?: number; className?: string }) {
  const r = 8 - stroke / 2 - 0.5, c = 2 * Math.PI * r;
  return (
    <svg className={`ui-spinner${className ? ` ${className}` : ""}`} width={size} height={size} viewBox="0 0 16 16" aria-hidden style={{ flexShrink: 0 }}>
      <circle cx="8" cy="8" r={r} fill="none" stroke="currentColor" strokeOpacity=".18" strokeWidth={stroke} />
      <circle className="ui-spinner-arc" cx="8" cy="8" r={r} fill="none" stroke="currentColor" strokeWidth={stroke} strokeLinecap="round"
        strokeDasharray={`${c * 0.28} ${c}`} />
    </svg>
  );
}
