// Release-notes parsing and version-change detection for post-update "What's New"
// and the Settings update card. Pure functions so they can be unit-tested cleanly.

export type ChangeCategory = "added" | "changed" | "fixed" | "removed" | "other";

export type InlineSpan =
  | { kind: "text"; text: string }
  | { kind: "strong"; text: string }
  | { kind: "code"; text: string }
  | { kind: "link"; text: string; href: string };

export type ReleaseBlock =
  | { kind: "bullet"; spans: InlineSpan[]; indent: number }
  | { kind: "paragraph"; spans: InlineSpan[] };

export interface ReleaseSection {
  heading: string | null;
  category: ChangeCategory;
  blocks: ReleaseBlock[];
}

export type VersionChange =
  | { kind: "ignore" }
  | { kind: "same" }
  | { kind: "fresh-install"; to: string }
  | { kind: "downgraded"; from: string; to: string }
  | { kind: "updated"; from: string | null; to: string };

const REPO_RELEASES_TAG_BASE = "https://github.com/Ahdeyyy/typwriter/releases/tag";

export function normalizeVersion(raw: string): string {
  return raw.trim().replace(/^v/i, "");
}

export function formatVersion(raw: string): string {
  const clean = normalizeVersion(raw);
  return clean ? `v${clean}` : "";
}

export function isNightlyVersion(raw: string): boolean {
  return /-nightly\.\d+/i.test(raw);
}

export function releaseUrlForVersion(raw: string): string {
  const clean = normalizeVersion(raw);
  if (!clean) return "https://github.com/Ahdeyyy/typwriter/releases";
  if (isNightlyVersion(clean)) return `${REPO_RELEASES_TAG_BASE}/nightly`;
  return `${REPO_RELEASES_TAG_BASE}/typwriter-v${clean}`;
}

interface ParsedSemver {
  major: number;
  minor: number;
  patch: number;
  prerelease: string | null;
}

function parseSemver(raw: string): ParsedSemver | null {
  const clean = normalizeVersion(raw);
  const match = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$/.exec(clean);
  if (!match) return null;
  return {
    major: Number(match[1]),
    minor: Number(match[2]),
    patch: Number(match[3]),
    prerelease: match[4] ?? null,
  };
}

/**
 * Compare two semver strings (including `-nightly.N` numeric prereleases).
 * Returns positive when `a > b`, negative when `a < b`, 0 when equal, or `null`
 * if either string is not valid semver.
 */
export function compareVersions(a: string, b: string): number | null {
  const pa = parseSemver(a);
  const pb = parseSemver(b);
  if (!pa || !pb) return null;

  if (pa.major !== pb.major) return pa.major - pb.major;
  if (pa.minor !== pb.minor) return pa.minor - pb.minor;
  if (pa.patch !== pb.patch) return pa.patch - pb.patch;

  // Release beats prerelease of the same x.y.z (0.10.0 > 0.10.0-nightly.12).
  if (pa.prerelease === pb.prerelease) return 0;
  if (pa.prerelease === null) return 1;
  if (pb.prerelease === null) return -1;

  const aParts = pa.prerelease.split(".");
  const bParts = pb.prerelease.split(".");
  const len = Math.max(aParts.length, bParts.length);
  for (let i = 0; i < len; i++) {
    const aPart = aParts[i];
    const bPart = bParts[i];
    if (aPart === undefined) return -1;
    if (bPart === undefined) return 1;
    const aNum = /^\d+$/.test(aPart);
    const bNum = /^\d+$/.test(bPart);
    if (aNum && bNum) {
      const diff = Number(aPart) - Number(bPart);
      if (diff !== 0) return diff;
    } else if (aNum !== bNum) {
      return aNum ? -1 : 1;
    } else {
      const diff = aPart.localeCompare(bPart);
      if (diff !== 0) return diff;
    }
  }
  return 0;
}

/**
 * Decide whether the running version represents a freshly installed app,
 * an upgrade that should show What's New, a downgrade, or an unchanged launch.
 */
export function detectVersionChange(
  currentVersion: string,
  lastSeenVersion: string | null,
  isExistingUser: boolean,
): VersionChange {
  const current = normalizeVersion(currentVersion);
  if (!current) return { kind: "ignore" };

  if (!lastSeenVersion || !normalizeVersion(lastSeenVersion)) {
    return isExistingUser
      ? { kind: "updated", from: null, to: current }
      : { kind: "fresh-install", to: current };
  }

  const previous = normalizeVersion(lastSeenVersion);
  if (current === previous) return { kind: "same" };

  const cmp = compareVersions(current, previous);
  if (cmp === 0) return { kind: "same" };
  if (cmp !== null && cmp < 0) return { kind: "downgraded", from: previous, to: current };
  return { kind: "updated", from: previous, to: current };
}

/**
 * True when the release body is empty or just CI's auto-generated draft stub
 * (e.g. `"0.10.0 Release"`).
 */
export function isPlaceholderReleaseBody(body: string | null | undefined, version: string): boolean {
  const trimmed = (body ?? "").trim();
  if (!trimmed) return true;
  const clean = normalizeVersion(version);
  if (clean && new RegExp(`^v?${clean.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s+release\\.?$`, "i").test(trimmed)) {
    return true;
  }
  return false;
}

export function classifyHeading(heading: string): ChangeCategory {
  if (/\b(removed|breaking|deprecated|dropped|deleted)\b/i.test(heading)) return "removed";
  if (/\b(added|new|features?|highlights?|introduced)\b/i.test(heading)) return "added";
  if (/\b(fix(ed|es)?|bug\s*fix(es)?|resolved)\b/i.test(heading)) return "fixed";
  if (/\b(changed|improved|improvements?|updated|enhancements?|performance|polish|refactored)\b/i.test(heading)) {
    return "changed";
  }
  return "other";
}

const INLINE_TOKEN_RE =
  /\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)|`([^`]+)`|\*\*([^*]+)\*\*|__([^_]+)__/g;

export function parseInlineSpans(text: string): InlineSpan[] {
  const spans: InlineSpan[] = [];
  let lastIndex = 0;

  for (const match of text.matchAll(INLINE_TOKEN_RE)) {
    const index = match.index ?? 0;
    if (index > lastIndex) {
      spans.push({ kind: "text", text: text.slice(lastIndex, index) });
    }
    if (match[1] !== undefined && match[2] !== undefined) {
      spans.push({ kind: "link", text: match[1], href: match[2] });
    } else if (match[3] !== undefined) {
      spans.push({ kind: "code", text: match[3] });
    } else if (match[4] !== undefined) {
      spans.push({ kind: "strong", text: match[4] });
    } else if (match[5] !== undefined) {
      spans.push({ kind: "strong", text: match[5] });
    }
    lastIndex = index + match[0].length;
  }

  if (lastIndex < text.length) {
    spans.push({ kind: "text", text: text.slice(lastIndex) });
  }

  return spans.length ? spans : [{ kind: "text", text }];
}

function stripMarkdownFormatting(text: string): string {
  return text
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/(\*\*|__|`)/g, "")
    .trim();
}

/**
 * Parse GitHub Release markdown into categorized sections, bullet lists, and
 * paragraphs with inline spans (bold, code, links). Drops empty wrapper headings
 * (like a top-level `# What's Changed` immediately followed by `## Added`).
 */
export function parseReleaseNotes(markdown: string | null | undefined): ReleaseSection[] {
  if (!markdown?.trim()) return [];

  // Remove HTML comments GitHub templates occasionally leave behind.
  const cleaned = markdown.replace(/<!--[\s\S]*?-->/g, "");
  const sections: ReleaseSection[] = [];
  let current: ReleaseSection | null = null;

  const ensureSection = () => {
    if (!current) {
      current = { heading: null, category: "other", blocks: [] };
      sections.push(current);
    }
    return current;
  };

  for (const rawLine of cleaned.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (!trimmed) continue;
    // Skip horizontal rules.
    if (/^([-*_])\1{2,}$/.test(trimmed)) continue;

    const headingMatch = /^#{1,6}\s+(.+)$/.exec(trimmed);
    if (headingMatch) {
      const heading = stripMarkdownFormatting(headingMatch[1].replace(/\s+#+\s*$/, ""));
      if (!heading) continue;
      current = {
        heading,
        category: classifyHeading(heading),
        blocks: [],
      };
      sections.push(current);
      continue;
    }

    const bulletMatch = /^(\s*)(?:[-*+]|\d+\.)\s+(.+)$/.exec(rawLine);
    if (bulletMatch) {
      const leadingSpaces = bulletMatch[1].replace(/\t/g, "  ").length;
      const indent = leadingSpaces >= 2 ? 1 : 0;
      const body = bulletMatch[2].trim();
      if (!body) continue;
      ensureSection().blocks.push({
        kind: "bullet",
        indent,
        spans: parseInlineSpans(body),
      });
      continue;
    }

    ensureSection().blocks.push({
      kind: "paragraph",
      spans: parseInlineSpans(trimmed),
    });
  }

  return sections.filter((section) => section.blocks.length > 0);
}
