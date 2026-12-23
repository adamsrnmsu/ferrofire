import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";

/** The width below which theme.css lays the page out for a phone. */
const SMALL = "(max-width: 700px)";

export const useSmallScreen = () =>
  useSyncExternalStore(
    (changed) => {
      const m = matchMedia(SMALL);
      m.addEventListener("change", changed);
      return () => m.removeEventListener("change", changed);
    },
    () => matchMedia(SMALL).matches,
  );

/** The header buttons a small screen has no room for. The items stay mounted while the menu is shut, so a dialog or a
 * download link that one of them holds survives. */
export function MoreMenu({ children }: { children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLSpanElement>(null);
  const toggle = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: Event) => !ref.current!.contains(e.target as Node) && setOpen(false);
    document.addEventListener("pointerdown", away, true);
    return () => document.removeEventListener("pointerdown", away, true);
  }, [open]);
  const shut = () => {
    setOpen(false);
    toggle.current!.focus(); // an item that opens a dialog gets the focus back here
  };
  return (
    <span
      ref={ref}
      className="more"
      // Escape in an open submenu is the submenu's
      onKeyDown={(e) => e.key === "Escape" && open && !(e.target as Element).closest(".menu")?.querySelector(".drop") && shut()}
    >
      <button
        ref={toggle}
        className="btn"
        aria-haspopup="true"
        aria-expanded={open}
        onClick={(e) => {
          e.currentTarget.focus(); // Safari and Firefox on macOS do not: Escape must reach this menu
          setOpen(!open);
        }}
      >
        More
      </button>
      <div
        className={open ? "drop more-items open" : "drop more-items"}
        role="group"
        aria-label="More"
        onClick={(e) => {
          // an item that did its work shuts the menu; a submenu, Bundle (it shows its progress here) and a dialog do not
          const b = (e.target as Element).closest("button");
          if (b && !b.hasAttribute("aria-haspopup") && !b.closest(".bundle, .scrim")) shut();
        }}
      >
        {children}
      </div>
    </span>
  );
}
