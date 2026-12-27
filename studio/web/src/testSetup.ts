// jsdom has <dialog> without its modal methods: these move the focus as a browser does, and leave out the inert page
const openers = new WeakMap<HTMLDialogElement, Element | null>();
HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
  openers.set(this, document.activeElement);
  this.open = true;
  this.querySelector<HTMLElement>("[tabindex], input:not(:disabled), button:not(:disabled)")?.focus();
};
HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
  this.open = false;
  (openers.get(this) as HTMLElement | null)?.focus();
};
