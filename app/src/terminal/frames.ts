export type Frame =
  | { kind: "output"; data: Uint8Array }
  | { kind: "reset" }
  | { kind: "exited"; code: number | null }
  | { kind: "disconnected" };

/** Accepts what a channel `onmessage` may hand over: an ArrayBuffer, a view, or a number array. */
export type RawMessage = ArrayBuffer | ArrayBufferView | number[];

function toBytes(message: RawMessage): Uint8Array {
  if (message instanceof Uint8Array) return message;
  if (ArrayBuffer.isView(message)) {
    return new Uint8Array(message.buffer, message.byteOffset, message.byteLength);
  }
  if (Array.isArray(message)) return Uint8Array.from(message);
  return new Uint8Array(message);
}

export function decodeFrame(message: RawMessage): Frame {
  const bytes = toBytes(message);
  switch (bytes[0]) {
    case 0x00:
      return { kind: "output", data: bytes.subarray(1) };
    case 0x01:
      return { kind: "reset" };
    case 0x02: {
      try {
        const parsed = JSON.parse(new TextDecoder().decode(bytes.subarray(1))) as {
          code?: unknown;
        };
        return { kind: "exited", code: typeof parsed.code === "number" ? parsed.code : null };
      } catch {
        return { kind: "exited", code: null };
      }
    }
    case 0x03:
      return { kind: "disconnected" };
    default:
      throw new Error(`unknown terminal frame kind ${String(bytes[0])}`);
  }
}
