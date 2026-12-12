import { afterEach, describe, expect, it, vi } from "vitest";
import { whenFontsReady } from "./fonts";

afterEach(() => {
  vi.useRealTimers();
});

describe("whenFontsReady", () => {
  it("asks for the terminal font's regular and bold weights and resolves when they load", async () => {
    const load = vi.fn(async () => []);
    await expect(whenFontsReady({ load }, 1000)).resolves.toBeUndefined();
    expect(load).toHaveBeenCalledWith('13px "JetBrains Mono"');
    expect(load).toHaveBeenCalledWith('bold 13px "JetBrains Mono"');
  });

  it("waits for both weights, not just the first to load", async () => {
    vi.useFakeTimers();
    let boldLoaded: () => void = () => {};
    const load = vi.fn((font: string) =>
      font.startsWith("bold") ? new Promise<FontFace[]>((r) => (boldLoaded = () => r([]))) : Promise.resolve([]),
    );
    let settled = false;
    const p = whenFontsReady({ load }, 1500).then(() => {
      settled = true;
    });
    await vi.advanceTimersByTimeAsync(100);
    expect(settled).toBe(false);
    boldLoaded();
    await p;
    expect(settled).toBe(true);
  });

  it("calls onLate once when the fonts arrive after the timeout", async () => {
    vi.useFakeTimers();
    let loaded: () => void = () => {};
    const pending = new Promise<FontFace[]>((r) => (loaded = () => r([])));
    const onLate = vi.fn();
    await Promise.all([whenFontsReady({ load: () => pending }, 1500, onLate), vi.advanceTimersByTimeAsync(1500)]);
    expect(onLate).not.toHaveBeenCalled();
    loaded();
    await vi.advanceTimersByTimeAsync(0);
    expect(onLate).toHaveBeenCalledTimes(1);
  });

  it("does not call onLate when the fonts arrive in time", async () => {
    vi.useFakeTimers();
    const onLate = vi.fn();
    await whenFontsReady({ load: async () => [] }, 1500, onLate);
    await vi.advanceTimersByTimeAsync(2000);
    expect(onLate).not.toHaveBeenCalled();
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
