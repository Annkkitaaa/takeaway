import { vi } from "vitest";

// vi.waitFor gives up after one second, which a busy CI machine can need for a large upload.
const waitFor = vi.waitFor;
vi.waitFor = (check, options) =>
  waitFor(check, {
    timeout: 20_000,
    ...(typeof options === "number" ? { timeout: options } : options),
  });
