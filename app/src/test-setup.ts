// jsdom has no modal <dialog> support; emulate just enough of it for the tests.
if (typeof HTMLDialogElement !== "undefined") {
  const proto = HTMLDialogElement.prototype as HTMLDialogElement;
  proto.showModal = function showModal(this: HTMLDialogElement): void {
    this.setAttribute("open", "");
  };
  proto.close = function close(this: HTMLDialogElement): void {
    this.removeAttribute("open");
  };
}
