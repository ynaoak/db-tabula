import { LOGO_MARK_PATHS } from "./logo-mark";

interface LogoProps {
  /** Pixel size of the mark. Defaults to 24. */
  size?: number;
  className?: string;
}

/**
 * The db-tabula mark — two interlocking tables, the "relation" the product is
 * built around.
 *
 * The outlines live in `logo-mark.ts`, traced from `brand/app-icon.png` by
 * `scripts/gen-icons.py`, so this stays in step with the application icon and
 * the favicon. It draws the mark alone, with no plate, and fills with
 * `currentColor` so callers can tint it.
 */
export function Logo({ size = 24, className }: LogoProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 1024 1024"
      fill="none"
      className={className ?? "text-brand-500"}
      aria-hidden="true"
    >
      {LOGO_MARK_PATHS.map((d) => (
        <path key={d} d={d} fill="currentColor" />
      ))}
    </svg>
  );
}
