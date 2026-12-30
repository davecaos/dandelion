import { expect, test } from "vitest";
import { formatBytes } from "./format";

test.each([
  [0, "0 B"],
  [1023, "1023 B"],
  [1024, "1.0 KiB"],
  [1.5 * 1024 ** 2, "1.5 MiB"],
  [4 * 1024 ** 3, "4.0 GiB"],
  [2048 * 1024 ** 4, "2048.0 TiB"],
])("formats %d bytes as %s", (bytes, text) => {
  expect(formatBytes(bytes)).toBe(text);
});
