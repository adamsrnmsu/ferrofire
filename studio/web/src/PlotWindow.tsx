import { useEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";

/** Shows `children` in its own browser window, with the page's styles and theme. `onClose` runs when the browser blocks the window or the user closes it. */
export function PlotWindow({ title, onClose, children }: { title: string; onClose(blocked?: boolean): void; children: ReactNode }) {
  const [body, setBody] = useState<HTMLElement>();
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const w = window.open("", "ferrofire-plots", "width=1200,height=700");
    if (!w) return close.current(true);
    const d = w.document;
    d.title = title;
    document.querySelectorAll('link[rel="stylesheet"], style').forEach((e) => d.head.append(d.importNode(e, true)));
    const theme = document.documentElement.dataset["theme"];
    if (theme) d.documentElement.dataset["theme"] = theme;
    const div = d.createElement("div");
    // a full-height chain, so that the plots fill the window
    d.documentElement.style.height = "100%";
    Object.assign(d.body.style, { height: "100%", margin: "0" });
    div.style.height = "100%";
    d.body.append(div);
    setBody(div);
    const gone = () => close.current();
    w.addEventListener("pagehide", gone);
    return () => {
      w.removeEventListener("pagehide", gone);
      w.close();
    };
  }, [title]);
  return body ? createPortal(children, body) : null;
}
