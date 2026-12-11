import { confirmAction } from "../dialogs";
import { flush } from "./drafts";

/**
 * Saves every note before the app ends. True when it is safe to quit: everything saved, or the
 * user chose to quit and lose the text of the first note that could not be saved.
 */
export async function saveBeforeQuit(): Promise<boolean> {
  const failures = await flush();
  const first = failures[0];
  if (!first) return true;
  return confirmAction(
    `Couldn't save ${first.name}`,
    `${first.error}\n\nQuit anyway and lose the unsaved text?`,
    "Quit Anyway",
  );
}
