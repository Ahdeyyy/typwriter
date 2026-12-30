import { convertFileSrc } from '@tauri-apps/api/core';
import type { PreviewRenderer } from '#lib/types.ts';

/** Build the URL the webview uses to fetch a rendered preview page.
 *
 *  The Rust side registers a `previewimg` URI scheme that serves either PNG
 *  bytes keyed by `{fp}-{zoom}.png` or resolution-independent SVG bytes keyed
 *  by `{fp}.svg`. Going through the URI scheme keeps the IPC event payload
 *  tiny and lets the webview cache aggressively by URL.
 *
 *  Tauri's `convertFileSrc` handles per-platform URL shape:
 *    - Windows → `http://previewimg.localhost/{path}`
 *    - macOS / Linux → `previewimg://localhost/{path}`
 */
export function buildPreviewUrl(
    fingerprint: string,
    renderer: PreviewRenderer = 'png',
): string {
    if (renderer === 'svg') {
        const dash = fingerprint.indexOf('-');
        const fpHex = dash >= 0 ? fingerprint.slice(0, dash) : fingerprint;
        return convertFileSrc(`${fpHex}.svg`, 'previewimg');
    }
    return convertFileSrc(`${fingerprint}.png`, 'previewimg');
}
