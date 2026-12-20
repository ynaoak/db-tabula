import { useEffect, useState } from "react";

/**
 * Track a CSS media query from JavaScript.
 *
 * Tailwind's `hidden md:flex` is the cheaper way to switch a layout, and where
 * it works it is what this codebase uses. It cannot be used when the two
 * layouts would render the *same* controls, because both branches stay in the
 * DOM and only one is painted — duplicating every `data-testid`, and every
 * label a screen reader announces. Rendering one branch is the point here.
 */
export function useMediaQuery(query: string): boolean {
  const [matches, setMatches] = useState(() =>
    typeof window === "undefined" ? false : window.matchMedia(query).matches,
  );

  useEffect(() => {
    const mql = window.matchMedia(query);
    // Re-read on subscribe: the viewport can change between the initial state
    // and this effect (a rotation during hydration, a resized dev window).
    setMatches(mql.matches);
    const onChange = (e: MediaQueryListEvent) => setMatches(e.matches);
    mql.addEventListener("change", onChange);
    return () => mql.removeEventListener("change", onChange);
  }, [query]);

  return matches;
}

/** Tailwind's `lg` breakpoint — where the editor toolbar stops fitting. */
export const LG = "(min-width: 1024px)";
