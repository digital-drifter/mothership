/** The terminal font's weights: xterm draws bold text with the 700 face. */
const TERMINAL_FONTS = ['13px "JetBrains Mono"', 'bold 13px "JetBrains Mono"'];

/**
 * Resolves once every terminal font weight has loaded or failed to load, or `timeoutMs` has
 * passed, so a caller can re-measure text without ever waiting on it for long. Never rejects.
 * When the timeout wins, `onLate` is called once the fonts do settle, to re-measure again.
 */
export function whenFontsReady(
  fonts: Pick<FontFaceSet, "load"> | undefined,
  timeoutMs: number,
  onLate?: () => void,
): Promise<void> {
  if (!fonts) return Promise.resolve();
  return new Promise<void>((resolve) => {
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      resolve();
    }, timeoutMs);
    const done = (): void => {
      clearTimeout(timer);
      if (timedOut) onLate?.();
      else resolve();
    };
    const load = (font: string): Promise<unknown> => {
      try {
        return fonts.load(font);
      } catch (error) {
        return Promise.reject(error);
      }
    };
    void Promise.allSettled(TERMINAL_FONTS.map(load)).then(done);
  });
}
