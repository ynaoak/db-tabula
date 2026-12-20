import { useCallback, useEffect, useRef, useState } from "react";

export interface OpenMenuItem {
  /** Stable test id (kept from the old top-level buttons, e.g. `connect-open`). */
  testId: string;
  label: string;
  /** One-line explanation shown under the label. */
  description: string;
  onSelect: () => void;
}

interface Props {
  /** Trigger label (e.g. "Open"). */
  label: string;
  items: OpenMenuItem[];
}

/**
 * Compact dropdown menu for lower-frequency entry points (Connect / Templates
 * / Import). App-styled like the existing modals: dark panel, Escape and
 * click-outside to close, ArrowUp/ArrowDown/Home/End to move between items.
 */
export function OpenMenu({ label, items }: Props) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const itemRefs = useRef<(HTMLButtonElement | null)[]>([]);

  const close = useCallback((refocus = false) => {
    setOpen(false);
    if (refocus) triggerRef.current?.focus();
  }, []);

  // Close on click/tap outside the menu.
  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) close();
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [open, close]);

  // Focus the first item when the menu opens.
  useEffect(() => {
    if (open) itemRefs.current[0]?.focus();
  }, [open]);

  const moveFocus = (delta: number) => {
    const buttons = itemRefs.current.filter(Boolean) as HTMLButtonElement[];
    if (buttons.length === 0) return;
    const active = document.activeElement;
    const idx = buttons.findIndex((b) => b === active);
    const next = idx === -1 ? 0 : (idx + delta + buttons.length) % buttons.length;
    buttons[next]?.focus();
  };

  const onMenuKeyDown = (e: React.KeyboardEvent) => {
    switch (e.key) {
      case "Escape":
        // Only when this menu is the thing open. Closing it returns focus to
        // its own trigger, which is still inside this handler's subtree — so
        // an unguarded case would swallow every later Escape and strand the
        // user inside whatever disclosure surrounds it.
        if (!open) return;
        e.preventDefault();
        // Escape means "close the innermost thing". This menu can sit inside
        // another one (the header's mobile panel), which must not close too.
        e.stopPropagation();
        close(true);
        break;
      case "ArrowDown":
        e.preventDefault();
        moveFocus(1);
        break;
      case "ArrowUp":
        e.preventDefault();
        moveFocus(-1);
        break;
      case "Home":
        e.preventDefault();
        itemRefs.current[0]?.focus();
        break;
      case "End":
        e.preventDefault();
        itemRefs.current[items.length - 1]?.focus();
        break;
      default:
        break;
    }
  };

  return (
    <div ref={rootRef} className="relative shrink-0" onKeyDown={onMenuKeyDown}>
      <button
        ref={triggerRef}
        type="button"
        data-testid="open-menu"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
        onKeyDown={(e) => {
          if (!open && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
            e.preventDefault();
            setOpen(true);
          }
        }}
        className={`flex items-center gap-1 text-xs px-2 py-1 rounded border transition-colors whitespace-nowrap ${
          open
            ? "bg-gray-700 text-gray-100 border-gray-600"
            : "bg-gray-800 hover:bg-gray-700 text-gray-300 border-gray-700"
        }`}
      >
        <svg aria-hidden="true" className="w-3.5 h-3.5" viewBox="0 0 20 20" fill="currentColor">
          <path d="M2 5.5A1.5 1.5 0 013.5 4h4.086a1.5 1.5 0 011.06.44l.915.914a.5.5 0 00.353.146H16.5A1.5 1.5 0 0118 7v7.5a1.5 1.5 0 01-1.5 1.5h-13A1.5 1.5 0 012 14.5v-9z" />
        </svg>
        {label}
        <svg
          aria-hidden="true"
          className="w-3 h-3 opacity-70"
          viewBox="0 0 20 20"
          fill="currentColor"
        >
          <path
            fillRule="evenodd"
            d="M5.23 7.21a.75.75 0 011.06.02L10 10.94l3.71-3.71a.75.75 0 111.06 1.06l-4.24 4.24a.75.75 0 01-1.06 0L5.23 8.29a.75.75 0 010-1.08z"
            clipRule="evenodd"
          />
        </svg>
      </button>

      {open && (
        <div
          role="menu"
          aria-label={label}
          className="absolute right-0 top-full z-40 mt-1 w-64 overflow-hidden rounded-lg
                     border border-gray-700 bg-gray-900 shadow-2xl"
        >
          {items.map((item, i) => (
            <button
              key={item.testId}
              ref={(el) => {
                itemRefs.current[i] = el;
              }}
              type="button"
              role="menuitem"
              data-testid={item.testId}
              onClick={() => {
                close();
                item.onSelect();
              }}
              className="block w-full px-3 py-2 text-left transition-colors
                         hover:bg-gray-800 focus:bg-gray-800 focus:outline-none"
            >
              <span className="block text-xs font-medium text-gray-200">{item.label}</span>
              <span className="mt-0.5 block text-[11px] leading-snug text-gray-500">
                {item.description}
              </span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
