import { expect, it } from "vitest";

it("fails sometimes", () => {
  expect(Math.random()).toBeGreaterThan(0.12);
});
