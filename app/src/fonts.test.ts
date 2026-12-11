import { afterEach, describe, expect, it, vi } from "vitest";
import { whenFontsReady } from "./fonts";

afterEach(() => {
  vi.useRealTimers();
});

describe("whenFontsReady", () => {
  it("asks for the terminal font and resolves when it loads", async () => {
    const load = vi.fn(async () => []);
    await expect(whenFontsReady({ load }, 1000)).resolves.toBeUndefined();
    expect(load).toHaveBeenCalledWith('13px "JetBrains Mono"');
  });

  it("resolves when loading fails", async () => {
    await expect(
      whenFontsReady(
        {
          load: async () => {
            throw new Error("x");
          },
        },
        1000,
      ),
    ).resolves.toBeUndefined();
  });

  it("resolves after the timeout when loading never settles", async () => {
    vi.useFakeTimers();
    let settled = false;
    const p = whenFontsReady({ load: () => new Promise(() => undefined) }, 1500).then(() => {
      settled = true;
    });
    vi.advanceTimersByTime(1499);
    await Promise.resolve();
    expect(settled).toBe(false);
    vi.advanceTimersByTime(1);
    await p;
    expect(settled).toBe(true);
  });

  it("resolves at once without a FontFaceSet", async () => {
    await expect(whenFontsReady(undefined, 1000)).resolves.toBeUndefined();
  });
});
