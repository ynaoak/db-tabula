import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";

interface Props {
  /** Accessible name for the trigger, e.g. "Menu". */
  label: string;
  /** Test id for the trigger button. */
  testId: string;
  /**
   * Panel contents. `close` is handed in so a link or button inside can
   * dismiss the menu — navigating and leaving the panel open over the new page
   * is the most common way this control gets it wrong.
   */
  children: (close: () => void) => ReactNode;
  className?: string;
  /**
   * ARIA role for the panel. `"menu"` is right for a list of links, and wrong
   * for the app header's panel, which holds selects and buttons — announcing
   * those as menu items promises arrow-key navigation that does not exist.
   */
  role?: "menu" | "group";
}

/**
 * The narrow-viewport disclosure: a hamburger that opens a panel under the
 * header.
 *
 * Follows the same rules as [`OpenMenu`] — Escape and click-outside close it,
 * focus returns to the trigger — because a second set of dropdown behaviours
 * in one app is how you end up with one of them subtly broken. What differs is
 * the shape: this panel is full-width and stacks its contents, since at 390px
 * there is no room for a floating menu beside anything.
 */
export function MobileMenu({ label, testId, children, className = "", role = "group" }: Props) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);

  const close = useCallback((refocus = false) => {
    setOpen(false);
    if (refocus) triggerRef.current?.focus();
  }, []);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) close();
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [open, close]);

  // A viewport that grows past the breakpoint unmounts this component, but a
  // panel left open while it is still mounted would sit over the page with no
  // visible trigger. Closing on Escape is the keyboard escape hatch.
  const onKeyDown = (e: React.KeyboardEvent) => {
    // `defaultPrevented` means something inside already handled Escape — a
    // nested dropdown, or a native <select> closing its own popup. Closing the
    // whole panel on top of that takes away more than the user asked for.
    if (e.key === "Escape" && !e.defaultPrevented) {
      e.preventDefault();
      close(true);
    }
  };

  return (
    <div ref={rootRef} className={`relative shrink-0 ${className}`} onKeyDown={onKeyDown}>
      <button
        ref={triggerRef}
        type="button"
        data-testid={testId}
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        className={`flex h-8 w-8 items-center justify-center rounded-md border transition-colors ${
          open
            ? "border-gray-600 bg-gray-700 text-gray-100"
            : "border-gray-700 bg-gray-800 text-gray-300 hover:bg-gray-700"
        }`}
      >
        {/* Three bars, or an X once open — the state is the icon. */}
        <svg
          aria-hidden="true"
          className="h-4 w-4"
          viewBox="0 0 20 20"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.8"
          strokeLinecap="round"
        >
          {open ? (
            <>
              <path d="M5 5l10 10" />
              <path d="M15 5L5 15" />
            </>
          ) : (
            <>
              <path d="M3 6h14" />
              <path d="M3 10h14" />
              <path d="M3 14h14" />
            </>
          )}
        </svg>
      </button>

      {open && (
        <div
          role={role}
          aria-label={label}
          data-testid={`${testId}-panel`}
          // Anchored to the viewport's right edge rather than the button, so a
          // wide panel cannot itself become the thing that overflows.
          className="absolute right-0 top-full z-40 mt-1 flex w-[min(18rem,calc(100vw-1.5rem))]
                     flex-col gap-1 rounded-lg border border-gray-700 bg-gray-900 p-2 shadow-2xl"
        >
          {children(() => close())}
        </div>
      )}
    </div>
  );
}
