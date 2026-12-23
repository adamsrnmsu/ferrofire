import { useLayoutEffect, useRef, type ReactNode } from "react";

interface Props {
  label: string;
  /** more classes for the box */
  className?: string;
  /** Escape, or a press on the dimmed page */
  onClose(): void;
  /** false: only Escape and the box's own buttons close it */
  outside?: boolean;
  /** where the focus goes on the way out when the opener is gone (the header folded or unfolded): the first match */
  back?: string;
  children: ReactNode;
}

/** A box over the dimmed page. The browser's modal dialog keeps the focus inside and gives it back to the opener. */
export function Modal({ label, className = "", onClose, outside = true, back, children }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  // a layout effect: its cleanup runs while the dialog is still in the page, so close() can return the focus
  useLayoutEffect(() => {
    const d = ref.current!;
    d.showModal();
    return () => {
      d.close();
      const at = document.activeElement;
      // the browser had nothing to return to: the focus is nowhere, or still in the closed box
      if (back && (!at || at === document.body || d.contains(at))) document.querySelector<HTMLElement>(back)?.focus();
    };
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <dialog
      ref={ref}
      className="scrim"
      role="dialog"
      aria-label={label}
      onCancel={(e) => {
        // a file input inside sends its own `cancel` up here
        if (e.target !== e.currentTarget) return;
        e.preventDefault();
        onClose();
      }}
      onMouseDown={(e) => outside && e.target === e.currentTarget && onClose()}
    >
      <div className={`dialog ${className}`.trim()}>{children}</div>
    </dialog>
  );
}
