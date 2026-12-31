import { describe, expect, test } from "bun:test";
import {
  classifyHeading,
  compareVersions,
  detectVersionChange,
  isPlaceholderReleaseBody,
  parseReleaseNotes,
} from "./release-notes.ts";

describe("mobile release-notes helpers", () => {
  test("compares versions and detects upgrades vs fresh installs", () => {
    expect(compareVersions("0.10.0", "0.9.5")).toBeGreaterThan(0);
    expect(compareVersions("0.10.0-nightly.10", "0.10.0-nightly.2")).toBeGreaterThan(0);
    expect(detectVersionChange("0.10.0", null, false)).toEqual({
      kind: "fresh-install",
      to: "0.10.0",
    });
    expect(detectVersionChange("0.10.0", null, true)).toEqual({
      kind: "updated",
      from: null,
      to: "0.10.0",
    });
    expect(detectVersionChange("0.10.0", "0.9.5", true)).toEqual({
      kind: "updated",
      from: "0.9.5",
      to: "0.10.0",
    });
  });

  test("parses categorized markdown sections", () => {
    const sections = parseReleaseNotes("## Added\n- Dismissible toasts\n## Removed\n- Old option");
    expect(sections).toHaveLength(2);
    expect(sections[0].category).toBe("added");
    expect(sections[1].category).toBe("removed");
    expect(classifyHeading("Breaking Changes")).toBe("removed");
    expect(isPlaceholderReleaseBody("0.10.0 Release", "0.10.0")).toBe(true);
  });
});
