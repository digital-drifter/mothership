import { describe, expect, it } from "vitest";
import { decodeFrame } from "./frames";

function buf(...bytes: number[]): ArrayBuffer {
  return new Uint8Array(bytes).buffer;
}

describe("decodeFrame", () => {
  it("decodes output, keeping bytes of 0x80 and above", () => {
    const frame = decodeFrame(buf(0x00, 0x68, 0x80, 0xff));
    expect(frame.kind).toBe("output");
    if (frame.kind === "output") {
      expect(Array.from(frame.data)).toEqual([0x68, 0x80, 0xff]);
    }
  });

  it("decodes an empty output frame", () => {
    const frame = decodeFrame(buf(0x00));
    expect(frame.kind === "output" && frame.data.length).toBe(0);
  });

  it("decodes reset", () => {
    expect(decodeFrame(buf(0x01))).toEqual({ kind: "reset" });
  });

  it("decodes exited with a code", () => {
    const json = new TextEncoder().encode('{"code":2}');
    expect(decodeFrame(new Uint8Array([0x02, ...json]).buffer)).toEqual({
      kind: "exited",
      code: 2,
    });
  });

  it("decodes exited with a null code", () => {
    const json = new TextEncoder().encode('{"code":null}');
    expect(decodeFrame(new Uint8Array([0x02, ...json]).buffer)).toEqual({
      kind: "exited",
      code: null,
    });
  });

  it("treats unreadable exited JSON as no code", () => {
    expect(decodeFrame(buf(0x02, 0x7b))).toEqual({ kind: "exited", code: null });
  });

  it("decodes disconnected", () => {
    expect(decodeFrame(buf(0x03))).toEqual({ kind: "disconnected" });
  });

  it("accepts a number array, as a JSON-delivered raw body would be", () => {
    expect(decodeFrame([0x00, 0x41] as unknown as ArrayBuffer)).toEqual({
      kind: "output",
      data: new Uint8Array([0x41]),
    });
  });

  it("throws on an unknown kind", () => {
    expect(() => decodeFrame(buf(0x09))).toThrow();
    expect(() => decodeFrame(buf())).toThrow();
  });
});
