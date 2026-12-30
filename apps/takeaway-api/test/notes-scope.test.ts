import { describe, expect, it } from "vitest";
import { NOTES_SCOPE, SCOPE, scoped, type Body } from "../src/llm";
import type { AiFeature } from "../src/platform";

const rule = (feature?: AiFeature) => {
  const body: Body = { messages: [] };
  scoped(body, feature);
  return (body.system as { text: string }[])[0].text;
};

describe("the rule ahead of the app's instructions", () => {
  it("writes up a recording about anything", () => {
    for (const feature of [
      "meeting_summary",
      "note_title",
      "clean_copy",
    ] as const)
      expect(rule(feature), feature).toBe(NOTES_SCOPE);
    expect(NOTES_SCOPE).toContain("Never refuse");
  });

  it("keeps chat and the brief to the user's meetings", () => {
    for (const feature of [undefined, "note_chat", "meeting_brief"] as const)
      expect(rule(feature)).toBe(SCOPE);
  });
});
