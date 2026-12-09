import { effect } from "@preact/signals-core";
import { banner } from "./state";

/** Renders the `banner` signal into `root`, with a dismiss button. Returns a stop function. */
export function mountBanner(root: HTMLElement): () => void {
  return effect(() => {
    const message = banner.value;
    root.replaceChildren();
    if (!message) {
      return;
    }
    const bar = document.createElement("div");
    bar.className = `banner banner-${message.kind}`;
    bar.setAttribute("role", message.kind === "error" ? "alert" : "status");

    const text = document.createElement("span");
    text.className = "banner-text";
    text.textContent = message.text;

    const dismiss = document.createElement("button");
    dismiss.type = "button";
    dismiss.setAttribute("aria-label", "Dismiss");
    dismiss.textContent = "×";
    dismiss.addEventListener("click", () => {
      banner.value = null;
    });

    bar.append(text, dismiss);
    root.append(bar);
  });
}
