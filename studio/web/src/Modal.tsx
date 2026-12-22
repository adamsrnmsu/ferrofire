import { useLayoutEffect, useRef, type ReactNode } from "react";

interface Props {
  label: string;
  /** more classes for the box */
  className?: string;
  /** Escape, or a press on the dimmed page */
  onClose(): void;
  /** false: only Escape and the box's own buttons close it */
  outside?: boolean;
  children: ReactNode;
}

/** A box over the dimmed page. The browser's modal dialog keeps the focus inside and gives it back to the opener. */
export function Modal({ label, className = "", onClose, outside = true, children }: Props) {
  const ref = useRef<HTMLDialogElement>(null);
  // a layout effect: its cleanup runs while the dialog is still in the page, so close() can return the focus
  useLayoutEffect(() => {
    const d = ref.current!;
    d.showModal();
    return () => d.close();
  }, []);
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
