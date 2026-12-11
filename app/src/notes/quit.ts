import { confirmAction } from "../dialogs";
import { api, on } from "../ipc";
import { banner } from "../state";
import { flush, type SaveFailure } from "./drafts";

/** How long saving may take before the user is asked whether to quit anyway. */
export const SAVE_TIMEOUT_MS = 5000;

const LOSE_TEXT = "Quit anyway and lose the unsaved text?";

/** Asks whether to quit, given the notes that could not be saved (`null`: saving hung). */
function askToQuit(failures: SaveFailure[] | null): Promise<boolean> {
  if (failures === null) {
    return confirmAction(
      "Couldn't save your notes",
      `Saving is taking too long.\n\n${LOSE_TEXT}`,
      "Quit Anyway",
    );
  }
  const [first] = failures;
  if (failures.length === 1 && first) {
    return confirmAction(`Couldn't save ${first.name}`, `${first.error}\n\n${LOSE_TEXT}`, "Quit Anyway");
  }
  const lines = failures.map((f) => `${f.name}: ${f.error}`).join("\n");
  return confirmAction(`Couldn't save ${failures.length} notes`, `${lines}\n\n${LOSE_TEXT}`, "Quit Anyway");
}

/**
 * Saves every note before the app ends. True when it is safe to quit: everything saved, or the
 * user chose to quit and lose the text that could not be saved (or that took too long to save).
 */
export async function saveBeforeQuit(): Promise<boolean> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timedOut = new Promise<null>((resolve) => {
    timer = setTimeout(() => resolve(null), SAVE_TIMEOUT_MS);
  });
  const failures = await Promise.race([flush(), timedOut]);
  clearTimeout(timer);
  if (failures !== null && failures.length === 0) return true;
  return askToQuit(failures);
}

let quitting = false;

/** Saves the notes, then quits. A second request while one is being handled is ignored. */
async function handleQuitRequest(): Promise<void> {
  if (quitting) return;
  quitting = true;
  try {
    if (await saveBeforeQuit()) await api.quit();
  } catch (error) {
    banner.value = { kind: "error", text: String(error) };
  } finally {
    quitting = false;
  }
}

/**
 * Answers the backend's `quit-requested`, then tells the backend it is listening: until then, and
 * whenever this page does not say it received a request, the backend quits without it.
 */
export async function listenForQuit(): Promise<void> {
  await on("quit-requested", () => {
    // Unanswered, the backend quits on its own after a few seconds: nothing else to do.
    void api.quitReceived().catch(() => {});
    void handleQuitRequest();
  });
  await api.quitListenerReady();
}
