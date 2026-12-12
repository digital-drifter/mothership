export function isMac(userAgent: string): boolean {
  return /Macintosh|Mac OS X/.test(userAgent);
}

export function applyPlatformClass(root: HTMLElement, userAgent: string): void {
  root.classList.remove("platform-mac", "platform-other");
  root.classList.add(isMac(userAgent) ? "platform-mac" : "platform-other");
}

export interface PaletteShortcut {
  label: string;
  matches: (event: KeyboardEvent) => boolean;
}

// Ctrl+K belongs to the shell on Windows and Linux, so the palette uses Ctrl+Shift+K there.
export function paletteShortcut(mac: boolean): PaletteShortcut {
  const matches = (event: KeyboardEvent): boolean =>
    // Some keydown events (autofill, IME) carry no `key`.
    typeof event.key === "string" &&
    event.key.toLowerCase() === "k" &&
    !event.altKey &&
    (mac
      ? event.metaKey && !event.ctrlKey && !event.shiftKey
      : event.ctrlKey && event.shiftKey && !event.metaKey);
  return { label: mac ? "⌘K" : "Ctrl+Shift+K", matches };
}
