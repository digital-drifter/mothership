export type ClipboardAction = "copy" | "paste" | null;

/**
 * What a key press does with the clipboard where no Edit menu handles it (Windows and Linux).
 * Ctrl+C copies only on Windows and only with a selection: otherwise it interrupts the program.
 * Plain Ctrl+V pastes on Windows, as in Windows Terminal; Linux terminals keep it for the program.
 */
export function clipboardAction(
  event: Pick<KeyboardEvent, "type" | "key" | "ctrlKey" | "shiftKey" | "altKey" | "metaKey">,
  platform: { mac: boolean; windows: boolean },
  hasSelection: boolean,
): ClipboardAction {
  if (platform.mac || event.type !== "keydown") return null;
  if (!event.ctrlKey || event.altKey || event.metaKey) return null;
  if (!event.shiftKey && !platform.windows) return null;
  const key = event.key.toLowerCase();
  if (key === "v") return "paste";
  if (key === "c" && (hasSelection || event.shiftKey)) return "copy";
  return null;
}
