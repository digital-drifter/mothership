export function isMac(userAgent: string): boolean {
  return /Macintosh|Mac OS X/.test(userAgent);
}

export function isWindows(userAgent: string): boolean {
  return /Windows/.test(userAgent);
}

export function applyPlatformClass(root: HTMLElement, userAgent: string): void {
  root.classList.remove("platform-mac", "platform-other");
  root.classList.add(isMac(userAgent) ? "platform-mac" : "platform-other");
}

export interface Shortcut {
  label: string;
  matches: (event: KeyboardEvent) => boolean;
}

/** Cmd+letter on macOS. Elsewhere Ctrl+letter belongs to the shell, so it is Ctrl+Shift+letter. */
function shortcutFor(letter: string, mac: boolean): Shortcut {
  const matches = (event: KeyboardEvent): boolean =>
    // Some keydown events (autofill, IME) carry no `key`.
    typeof event.key === "string" &&
    event.key.toLowerCase() === letter &&
    !event.altKey &&
    (mac ? event.metaKey && !event.ctrlKey && !event.shiftKey : event.ctrlKey && event.shiftKey && !event.metaKey);
  const upper = letter.toUpperCase();
  return { label: mac ? `⌘${upper}` : `Ctrl+Shift+${upper}`, matches };
}

export function paletteShortcut(mac: boolean): Shortcut {
  return shortcutFor("k", mac);
}

export function findShortcut(mac: boolean): Shortcut {
  return shortcutFor("f", mac);
}
