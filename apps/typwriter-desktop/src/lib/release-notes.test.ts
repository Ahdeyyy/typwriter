import { describe, expect, test } from "bun:test";
import {
  classifyHeading,
  compareVersions,
  detectVersionChange,
  isPlaceholderReleaseBody,
  parseInlineSpans,
  parseReleaseNotes,
  releaseUrlForVersion,
} from "./release-notes.ts";

describe("compareVersions", () => {
  test("orders stable and nightly semver builds accurately", () => {
    expect(compareVersions("0.10.0", "0.9.5")).toBeGreaterThan(0);
    expect(compareVersions("0.9.5", "0.10.0")).toBeLessThan(0);
    expect(compareVersions("v0.10.0", "0.10.0")).toBe(0);
    expect(compareVersions("0.10.0-nightly.12", "0.10.0-nightly.9")).toBeGreaterThan(0);
    expect(compareVersions("0.10.0", "0.10.0-nightly.12")).toBeGreaterThan(0);
    expect(compareVersions("0.10.1-nightly.1", "0.10.0")).toBeGreaterThan(0);
    expect(compareVersions("invalid", "0.10.0")).toBeNull();
  });
});

describe("detectVersionChange", () => {
  test("silently records fresh installs instead of interrupting first launch", () => {
    expect(detectVersionChange("0.10.0", null, false)).toEqual({
      kind: "fresh-install",
      to: "0.10.0",
    });
  });

  test("treats missing lastSeenVersion on an existing install as an upgrade", () => {
    expect(detectVersionChange("0.10.0", null, true)).toEqual({
      kind: "updated",
      from: null,
      to: "0.10.0",
    });
  });

  test("detects upgrades, same version, and downgrades", () => {
    expect(detectVersionChange("0.10.0", "0.10.0", true)).toEqual({ kind: "same" });
    expect(detectVersionChange("0.10.0", "0.9.5", true)).toEqual({
      kind: "updated",
      from: "0.9.5",
      to: "0.10.0",
    });
    expect(detectVersionChange("0.9.5", "0.10.0", true)).toEqual({
      kind: "downgraded",
      from: "0.10.0",
      to: "0.9.5",
    });
  });
});

describe("parseReleaseNotes", () => {
  test("categorizes added, changed, fixed, and removed sections and drops wrapper headings", () => {
    const md = `
<!-- release template comment -->
# What's Changed

## Added
- Dismiss button on **all toasts** via \`closeButton\`
  - Touch-friendly spacing on mobile

## Removed
- Legacy sync toggle ([details](https://github.com/Ahdeyyy/typwriter/pull/42))

## Bug Fixes
- Fixed preview scroll jitter
`;
    const sections = parseReleaseNotes(md);
    expect(sections).toHaveLength(3);
    expect(sections[0].heading).toBe("Added");
    expect(sections[0].category).toBe("added");
    expect(sections[0].blocks).toHaveLength(2);
    expect(sections[0].blocks[0]).toEqual({
      kind: "bullet",
      indent: 0,
      spans: [
        { kind: "text", text: "Dismiss button on " },
        { kind: "strong", text: "all toasts" },
        { kind: "text", text: " via " },
        { kind: "code", text: "closeButton" },
      ],
    });
    expect(sections[0].blocks[1]).toEqual({
      kind: "bullet",
      indent: 1,
      spans: [{ kind: "text", text: "Touch-friendly spacing on mobile" }],
    });

    expect(sections[1].heading).toBe("Removed");
    expect(sections[1].category).toBe("removed");
    expect(sections[2].heading).toBe("Bug Fixes");
    expect(sections[2].category).toBe("fixed");
  });

  test("rejects non-http(s) links when parsing inline spans", () => {
    const spans = parseInlineSpans("See [click](javascript:alert(1)) and [docs](https://typst.app)");
    expect(spans).toEqual([
      { kind: "text", text: "See [click](javascript:alert(1)) and " },
      { kind: "link", text: "docs", href: "https://typst.app" },
    ]);
  });

  test("classifies headings and detects placeholder bodies", () => {
    expect(classifyHeading("Breaking Changes")).toBe("removed");
    expect(classifyHeading("New Features")).toBe("added");
    expect(classifyHeading("Performance Improvements")).toBe("changed");
    expect(isPlaceholderReleaseBody("0.10.0 Release", "0.10.0")).toBe(true);
    expect(isPlaceholderReleaseBody("  ", "0.10.0")).toBe(true);
    expect(isPlaceholderReleaseBody("- Added dismiss buttons", "0.10.0")).toBe(false);
    expect(releaseUrlForVersion("0.10.0")).toBe(
      "https://github.com/Ahdeyyy/typwriter/releases/tag/typwriter-v0.10.0",
    );
    expect(releaseUrlForVersion("0.10.1-nightly.42")).toBe(
      "https://github.com/Ahdeyyy/typwriter/releases/tag/nightly",
    );
  });
});
