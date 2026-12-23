import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Modal } from "./Modal";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let host: HTMLElement;
let root: ReturnType<typeof createRoot>;
const onClose = vi.fn();
const box = () => host.querySelector("dialog")!;
const render = (outside?: boolean) =>
  act(async () => root.render(createElement(Modal, { label: "Test", onClose, outside, children: createElement("input", { type: "file" }) })));
const press = (el: Element) => act(async () => void el.dispatchEvent(new MouseEvent("mousedown", { bubbles: true })));

beforeEach(() => {
  onClose.mockReset();
  host = document.body.appendChild(document.createElement("div"));
  root = createRoot(host);
});
afterEach(async () => {
  await act(() => root.unmount());
  host.remove();
});

it("opens as a modal dialog and closes it on the way out", async () => {
  const [show, close] = [vi.spyOn(HTMLDialogElement.prototype, "showModal"), vi.spyOn(HTMLDialogElement.prototype, "close")];
  await render();
  expect(show).toHaveBeenCalledTimes(1);
  expect(close).not.toHaveBeenCalled();
  await act(async () => root.render(null));
  expect(close).toHaveBeenCalledTimes(1);
});

it("the browser's cancel (Escape) asks to close and leaves the closing to the owner", async () => {
  await render();
  const e = new Event("cancel", { cancelable: true });
  await act(async () => void box().dispatchEvent(e));
  expect(e.defaultPrevented).toBe(true);
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("a cancelled file picker inside does not close it", async () => {
  await render();
  await act(async () => void host.querySelector("input")!.dispatchEvent(new Event("cancel", { bubbles: true })));
  expect(onClose).not.toHaveBeenCalled();
});

it("a press on the dimmed page closes it, a press inside does not, and `outside: false` turns that off", async () => {
  await render();
  await press(host.querySelector(".dialog")!);
  expect(onClose).not.toHaveBeenCalled();
  await press(box());
  expect(onClose).toHaveBeenCalledTimes(1);
  await render(false);
  await press(box());
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("gives the focus to `back` when the opener is gone, and leaves it alone when the opener took it", async () => {
  const [opener, back] = [document.createElement("button"), document.createElement("button")];
  back.id = "back";
  document.body.append(opener, back);
  const show = () => act(async () => root.render(createElement(Modal, { label: "Test", onClose, back: "#back", children: createElement("input") })));
  opener.focus();
  await show();
  await act(async () => root.render(null));
  expect(document.activeElement).not.toBe(back);
  opener.focus();
  await show();
  opener.remove();
  await act(async () => root.render(null));
  expect(document.activeElement).toBe(back);
  back.remove();
});
