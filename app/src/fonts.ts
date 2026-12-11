/**
 * Resolves once the terminal font has loaded, failed to load, or `timeoutMs` has passed, so a
 * caller can re-measure text without ever waiting on it for long. Never rejects.
 */
export function whenFontsReady(
  fonts: Pick<FontFaceSet, "load"> | undefined,
  timeoutMs: number,
): Promise<void> {
  if (!fonts) return Promise.resolve();
  return new Promise<void>((resolve) => {
    const timer = setTimeout(resolve, timeoutMs);
    const done = (): void => {
      clearTimeout(timer);
      resolve();
    };
    try {
      fonts.load('13px "JetBrains Mono"').then(done, done);
    } catch {
      done();
    }
  });
}
