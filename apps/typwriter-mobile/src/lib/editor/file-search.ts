// Pure helpers for the Obsidian-style quick switcher (no Svelte/CM imports so
// they're unit-testable). Flattens the file tree and ranks files against a
// query with a light subsequence fuzzy match.

import type { FileNode } from "#lib/ipc/types.ts";

export interface FileEntry {
  name: string;
  relPath: string;
}

const entryMeta = new WeakMap<FileEntry, { nameLower: string; relPathLower: string }>();

/** Depth-first flatten of the tree to its files (directories excluded). */
export function flattenFiles(root: FileNode | null): FileEntry[] {
  const out: FileEntry[] = [];
  const walk = (node: FileNode) => {
    for (const child of node.children) {
      if (child.isDir) walk(child);
      else {
        const entry: FileEntry = { name: child.name, relPath: child.relPath };
        entryMeta.set(entry, {
          nameLower: child.name.toLowerCase(),
          relPathLower: child.relPath.toLowerCase(),
        });
        out.push(entry);
      }
    }
  };
  if (root) walk(root);
  return out;
}

function fuzzyScoreLower(t: string, q: string): number | null {
  if (!q) return 0;
  let ti = 0;
  let score = 0;
  let streak = 0;
  for (let qi = 0; qi < q.length; qi++) {
    const ch = q[qi]!;
    const found = t.indexOf(ch, ti);
    if (found === -1) return null;
    // Reward contiguous runs and matches near the start.
    streak = found === ti ? streak + 1 : 0;
    score += 10 + streak * 5 - Math.min(found - ti, 10);
    ti = found + 1;
  }
  return score;
}

/**
 * Score `text` against `query` as a case-insensitive subsequence. Returns a
 * higher score for earlier and more contiguous matches; `null` when `query`
 * is not a subsequence of `text`. An empty query matches everything (score 0).
 */
export function fuzzyScore(text: string, query: string): number | null {
  if (!query) return 0;
  return fuzzyScoreLower(text.toLowerCase(), query.toLowerCase());
}

/** Filter + rank entries by query, matching on the basename then full path. */
export function searchFiles(entries: FileEntry[], query: string): FileEntry[] {
  const q = query.trim().toLowerCase();
  if (!q) return entries;
  const scored: { entry: FileEntry; score: number }[] = [];
  for (const entry of entries) {
    const meta = entryMeta.get(entry);
    const nameScore = fuzzyScoreLower(meta ? meta.nameLower : entry.name.toLowerCase(), q);
    const pathScore = fuzzyScoreLower(meta ? meta.relPathLower : entry.relPath.toLowerCase(), q);
    const best =
      nameScore === null
        ? pathScore
        : pathScore === null
          ? nameScore
          : Math.max(nameScore + 5, pathScore); // prefer name matches
    if (best !== null) scored.push({ entry, score: best });
  }
  scored.sort((a, b) => b.score - a.score || a.entry.name.localeCompare(b.entry.name));
  return scored.map((s) => s.entry);
}
