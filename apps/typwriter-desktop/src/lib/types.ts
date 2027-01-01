// ─── Workspace ────────────────────────────────────────────────────────────────

export interface FileTreeEntry {
    name: string;
    path: string;
    is_dir: boolean;
    children: FileTreeEntry[];
}

export interface RecentWorkspaceEntry {
    path: string;
    name: string;
    /** Base64-encoded PNG thumbnail, if available. */
    thumbnail: string | null;
}

// ─── Editor / IDE ─────────────────────────────────────────────────────────────

export interface CompletionItem {
    kind: string;
    label: string;
    apply: string | null;
    detail: string | null;
}

export interface CompletionsResponse {
    /** Character offset at which the completion list should replace text. */
    from: number;
    completions: CompletionItem[];
}

/** Internally-tagged union (discriminant: `type`). */
export type TooltipResponse =
    | { type: 'text'; value: string }
    | { type: 'code'; text: string };

/** Internally-tagged union (discriminant: `type`). */
export type JumpResponse =
    | { type: 'file'; path: string; start_byte: number; end_byte: number }
    | { type: 'url'; url: string }
    | { type: 'position'; page: number; x: number; y: number };

/** Filesystem metadata for a file the editor can't render. Every field is
 *  optional — a stat can fail, and not every filesystem records a birth time.
 *  Timestamps are milliseconds since the Unix epoch. */
/** A project-wide search hit. Offsets and columns are UTF-16 code units,
 *  CodeMirror's coordinate space. */
export interface SearchHit {
    path: string;
    /** 1-based. */
    line: number;
    /** The whole line, for display. */
    preview: string;
    matchStart: number;
    matchEnd: number;
    /** Absolute offset in the file, for jumping. */
    offset: number;
}

export interface SearchResults {
    hits: SearchHit[];
    filesSearched: number;
    /** True when the hit cap cut the list short. */
    truncated: boolean;
}

export interface SearchQuery {
    query: string;
    caseSensitive: boolean;
    wholeWord: boolean;
    regex: boolean;
    /** Empty means every text file. */
    extensions: string[];
}

export interface ReplaceOutcome {
    filesChanged: number;
    replacements: number;
    /** Restore point taken before writing. */
    restorePoint: string | null;
}

export interface TemplateMetadata {
    path: string;
    entrypoint: string;
}

/** One package from the Typst Universe index, versions folded together. */
export interface PackageEntry {
    namespace: string;
    name: string;
    /** Newest version. */
    version: string;
    /** Every listed version, newest first. */
    versions: string[];
    description: string | null;
    isTemplate?: boolean;
    template?: TemplateMetadata | null;
}

export interface InitWorkspaceResult {
    workspacePath: string;
    entrypoint: string;
}

export interface FileMeta {
    size: number | null;
    modified: number | null;
    created: number | null;
    readonly: boolean | null;
}

/** Internally-tagged union (discriminant: `type`). */
export type FileContentResponse =
    | { type: 'text'; content: string }
    | { type: 'image'; path: string; mime: string }
    | { type: 'unsupported'; meta: FileMeta };

/** One citation target from a parsed bibliography file (Rust
 *  `commands/bibliography.rs` → `BibEntryDto`). */
export interface BibEntryDto {
    key: string;
    entryType: string;
    title: string | null;
    author: string | null;
    year: string | null;
}

// ─── Click / Jump ─────────────────────────────────────────────────────────────

/** A rectangle on a preview page, in typst points with the origin at the page's
 *  top-left corner. */
export interface PreviewHighlightRect {
    x: number;
    y: number;
    width: number;
    height: number;
}

export interface PreviewPositionResponse {
    /** 0-based page index. */
    page: number;
    /** Horizontal offset in typst points from the left edge of the page. */
    x: number;
    /** Vertical offset in typst points from the top edge of the page. */
    y: number;
    /** Width of the resolved page in typst points (for placing highlights as a
     *  fraction of the displayed image). */
    page_width: number;
    /** Height of the resolved page in typst points. */
    page_height: number;
    /** Rectangles covering the text run the caret maps to on the resolved page —
     *  one per rendered line. Empty when there's nothing to highlight. */
    highlights: PreviewHighlightRect[];
}

/** A scroll-to request for the preview pane, published on the shared
 *  `preview:scrollTarget` channel so every window showing the preview follows.
 *  Offsets are typst points from the page's top-left corner. */
export interface PreviewScrollTarget {
    /** 0-based page index. */
    page: number;
    /** Horizontal offset in typst points from the left edge of the page. */
    x: number;
    /** Vertical offset in typst points from the top edge of the page. */
    y: number;
    /** Land without the smooth animation — a document switch resets the reader
     *  to the first page rather than travelling there. */
    instant?: boolean;
}

export type CompileReason =
    | 'typing'
    | 'save'
    | 'watcher'
    | 'explicit'
    | 'main_file'
    | 'zoom';

export type PreviewRenderer = 'png' | 'svg';

export interface PageSvgResponse {
    page: number;
    fingerprint: string;
    svg: string;
    width_pt: number;
    height_pt: number;
}

// ─── Extensions ───────────────────────────────────────────────────────────────

export type ExtensionScope = 'builtin' | 'user' | 'workspace';

export interface ExtensionCommandDef {
    id: string;
    title: string;
    description?: string | null;
    keywords: string[];
    default_shortcut?: string | null;
    when: 'typst-editor' | 'text-editor' | 'always' | string;
    handler: string;
}

export interface ExtensionHooksDef {
    on_paste?: string | null;
    paste_priority?: number | null;
    slide_plan?: string | null;
    transition?: string | null;
    animate_element?: string | null;
}

export interface ExtensionSettingOption {
    value: string;
    label: string;
}

export interface ExtensionSettingDef {
    key: string;
    title: string;
    description?: string | null;
    type: 'bool' | 'string' | 'number' | 'select';
    default: unknown;
    options: ExtensionSettingOption[];
    min?: number | null;
    max?: number | null;
    step?: number | null;
}

export interface ExtensionInfo {
    id: string;
    name: string;
    version: string;
    description: string;
    author: string;
    scope: ExtensionScope;
    valid: boolean;
    enabled: boolean;
    trusted: boolean;
    content_hash: string | null;
    quarantined: boolean;
    last_error: string | null;
    permissions: string[];
    uses: string[];
    api_exports: string[];
    requires_renderer: PreviewRenderer | null;
    commands: ExtensionCommandDef[];
    hooks: ExtensionHooksDef;
    paste_rank?: number | null;
    settings_schema: ExtensionSettingDef[];
    settings_values: Record<string, unknown>;
    dir_path: string | null;
}

export interface ExtensionScaffoldResult {
    id: string;
    dir_path: string;
    entry_path: string;
    manifest_path: string;
}

export interface ExtensionSourcePreview {
    id: string;
    name: string;
    manifest: string;
    entry_name: string;
    entry_source: string;
}

export interface ExtensionInstallResult {
    id: string;
    name: string;
    version: string;
    scope: string;
    dir_path: string;
    entry_path: string;
    manifest_path: string;
    file_count: number;
    replaced: boolean;
}

export interface TextEditEffect {
    from: number;
    to: number;
    insert: string;
}

export interface ToastEffect {
    level: 'info' | 'success' | 'warning' | 'error';
    message: string;
}

export interface EditorEffectPayload {
    edits: TextEditEffect[];
    cursor: number | null;
    toast: ToastEffect | null;
    handled: boolean;
}

export interface ValidatedKeyframe {
    offset?: number;
    [prop: string]: string | number | undefined;
}

export interface AnimationTrack {
    keyframes: ValidatedKeyframe[];
    duration_ms: number;
    delay_ms: number;
    easing: string;
    fill: FillMode;
}

export interface SlideTransitionSpec {
    outgoing: AnimationTrack | null;
    incoming: AnimationTrack | null;
    morph_labels: string[];
    morph_duration_ms: number;
    morph_easing: string;
}

export type AnimationMode = 'enter' | 'emphasis' | 'exit';

export interface ElementAnimationSpec {
    target: string;
    mode: AnimationMode;
    track: AnimationTrack;
}

export interface SlideStepTarget {
    target: string;
    step: number;
    mode: AnimationMode;
}

export interface SlidePlanEntry {
    page: number;
    notes: string | null;
    steps: number;
    hidden_initially: string[];
    step_targets: SlideStepTarget[];
    has_enter_animations: boolean;
    transition_hint: string | null;
}

export interface PresentationPlan {
    extension_id: string | null;
    requires_svg: boolean;
    slides: SlidePlanEntry[];
    warnings?: string[];
}

// ─── Export configs ───────────────────────────────────────────────────────────

export interface PdfExportConfig {
    path: string;
    title?: string | null;
    author?: string | null;
    /**
     * PDF standard(s): "1.4", "1.7", "2.0", "a-2b", "ua-1", etc. Multiple
     * compatible standards can be combined with "+" (e.g. "a-2b+ua-1"). Omit
     * for default (1.7).
     */
    pdf_standard?: string | null;
    /** Stamp the current local date as the PDF creation timestamp. */
    include_date?: boolean | null;
    /** Human-readable (uncompressed) PDF. Omit/false for a smaller file. */
    pretty?: boolean | null;
}

export interface PngExportConfig {
    dir: string;
    /** Pixels per point. 1.0 → 72 dpi, 2.0 → 144 dpi (retina). */
    scale?: number | null;
    prefix?: string | null;
    /** Page range string like "1-3, 5, 7-9". Omit for all pages. */
    page_range?: string | null;
}

export interface SvgExportConfig {
    dir: string;
    prefix?: string | null;
    /** Page range string like "1-3, 5, 7-9". Omit for all pages. */
    page_range?: string | null;
}

export interface HtmlExportConfig {
    path: string;
    /** Human-readable (indented) HTML. Omit/false for minified output. */
    pretty?: boolean | null;
}

// ─── Diagnostics ──────────────────────────────────────────────────────────────

export interface DiagnosticRange {
    start_line: number;
    start_col: number;
    end_line: number;
    end_col: number;
}

export interface SerializedDiagnostic {
    /** `"error"` or `"warning"` */
    severity: string;
    message: string;
    hints: string[];
    /** Workspace-relative path, if the span resolves to a local file. */
    file_path: string | null;
    range: DiagnosticRange | null;
}

// ─── Event payloads ───────────────────────────────────────────────────────────

export interface DiagnosticsPayload {
    errors: SerializedDiagnostic[];
    warnings: SerializedDiagnostic[];
}

export interface TotalPagesPayload {
    count: number;
}

export interface PageUpdatedPayload {
    index: number;
    /** Hex-encoded page fingerprint. Use `buildPreviewUrl` to turn this into
     *  the `previewimg://` URL that the webview fetches the PNG from. */
    fingerprint: string;
}

export interface PageRemovedPayload {
    index: number;
}

export interface CompileStatePayload {
    status: 'started' | 'idle';
    revision: number;
    reason: CompileReason;
    /** The pages on screen are from an older compile: the most recent one
     *  failed to produce a document. The backend keeps the last good render
     *  rather than blanking the pane, so this is how the UI knows to say so. */
    stale: boolean;
}

/** What happened to a path on disk between two quiet moments — mirrors
 *  `ChangeKind` in src-tauri/src/workspace/watcher.rs. */
export type WorkspaceChangeKind = 'created' | 'modified' | 'removed' | 'renamed';

export interface WorkspaceFileChange {
    /** Absolute path. For a rename this is where the entry *was*. */
    path: string;
    kind: WorkspaceChangeKind;
    /** Where a renamed entry landed. Absent for every other kind. */
    to?: string;
    /** Whether the entry is a directory. Always false for `removed`, where
     *  there is nothing left to ask — a removed path is treated as covering
     *  everything beneath it either way. */
    isDir: boolean;
}

export interface WorkspaceFilesChangedPayload {
    changes: WorkspaceFileChange[];
}

// ─── Versioning / Restore points ──────────────────────────────────────────────

export type CommitTrigger =
    | 'initial'
    | 'manual'
    | 'save'
    | 'compile'
    | 'pre_restore'
    | 'file_op';

export interface RestorePoint {
    /** Full 64-char sha-256 hex snapshot id. */
    id: string;
    parent_id: string | null;
    message: string;
    trigger: CommitTrigger;
    timestamp_seconds: number;
    /** Workspace-relative, forward-slash paths whose tree entry differs from
     *  the parent's. For the initial commit, every file is listed. */
    changed_files: string[];
}

export type FileDiffStatus = 'added' | 'removed' | 'modified';

export interface FileDiff {
    /** Workspace-relative, forward-slash path. */
    path: string;
    status: FileDiffStatus;
    /** `true` when either side is non-UTF-8 or above the size cap. */
    binary: boolean;
    before: string | null;
    after: string | null;
    before_bytes: number;
    after_bytes: number;
}

export interface WorkspaceDiff {
    files: FileDiff[];
}

// ─── Page-level diff ──────────────────────────────────────────────────────────
//
// "Which pages changed since this restore point." Computed by compiling the
// snapshot and aligning its page fingerprints against the current document's,
// so it arrives asynchronously over `vcs:page-diff` rather than as a command
// return value — see `vcsPageDiffRequest`.

export type PageChangeKind = 'unchanged' | 'changed' | 'added' | 'removed';

/** Which of the two compared documents a full-size page render comes from. */
export type PageDiffSide = 'before' | 'after';

export interface PageDiffEntry {
    kind: PageChangeKind;
    /** 0-based page index in the older document; `null` for added pages. */
    before_index: number | null;
    /** 0-based page index in the newer document; `null` for removed pages. */
    after_index: number | null;
    /** `previewimg://` path component for the thumbnail, or `null` when the
     *  page doesn't exist on that side or fell outside the render budget. */
    before_key: string | null;
    after_key: string | null;
}

export interface PageDiffPayload {
    request_id: number;
    from_id: string;
    /** `null` when the comparison target is the current working document. */
    to_id: string | null;
    before_pages: number;
    after_pages: number;
    changed: number;
    added: number;
    removed: number;
    unchanged: number;
    entries: PageDiffEntry[];
    /** Some entries carry no thumbnails: the render budget ran out. */
    truncated: boolean;
    elapsed_ms: number;
}

export interface PageDiffStartedPayload {
    request_id: number;
}

export interface PageDiffErrorPayload {
    request_id: number;
    message: string;
}

// ─── Grammar checking ─────────────────────────────────────────────────────────

export type GrammarDialect =
    | 'american'
    | 'british'
    | 'canadian'
    | 'australian'
    | 'indian';

/** Which reader a file gets. `data` formats are masked down to the prose-bearing
 *  parts before checking; unlisted file types aren't checked at all. */
export type CheckedFormat =
    | 'typst'
    | 'markdown'
    | 'plain-text'
    | { data: 'json' | 'yaml' | 'toml' | 'csv' | 'xml' | 'bib-tex' };

/** Why a report came back empty. */
export type GrammarSkipReason = 'disabled' | 'file-disabled' | 'unsupported-format';

/** A suggested edit. Offsets come from the owning lint. */
export type GrammarSuggestion =
    | { type: 'replace'; text: string }
    | { type: 'insert-after'; text: string }
    | { type: 'remove' };

export interface GrammarLint {
    /** Start offset in UTF-16 code units — directly usable as a CodeMirror position. */
    start: number;
    end: number;
    /** The text the lint covers. */
    text: string;
    message: string;
    /** Harper's category: `spelling`, `grammar`, `style`, … */
    kind: string;
    /** The rule that fired, so the UI can offer to disable it. */
    rule: string;
    /** Lower is more important. */
    priority: number;
    suggestions: GrammarSuggestion[];
}

export interface GrammarReport {
    filePath: string;
    /** `null` when the file's type has no reader. */
    format: CheckedFormat | null;
    /** Display name of `format` ("Typst", "BibTeX", …). */
    formatLabel: string | null;
    skipped: GrammarSkipReason | null;
    lints: GrammarLint[];
}

export interface GrammarConfig {
    enabled: boolean;
    dialect: GrammarDialect;
    /** Per-rule overrides keyed by Harper's rule name; absent = curated default. */
    rules: Record<string, boolean>;
    userDictionary: string[];
    /** Workspace-relative paths the user has opted out. */
    disabledFiles: string[];
}

export interface GrammarRuleInfo {
    name: string;
    description: string;
    enabled: boolean;
}

// ─── Presentation mode ────────────────────────────────────────────────────────

/** One connected display, as reported by the `list_displays` command. */
export interface DisplayInfo {
    /** Stable-ish OS identifier (`\.\DISPLAY2` on Windows) — what gets
     *  persisted when the user pins a display for presenting. */
    id: string;
    /** Raw monitor name, when the OS supplies one. */
    name: string | null;
    /** Origin in the virtual desktop, physical pixels. */
    x: number;
    y: number;
    /** Resolution in physical pixels. */
    width: number;
    height: number;
    scaleFactor: number;
    isPrimary: boolean;
    /** The display the main editor window is currently on. */
    isMainWindow: boolean;
}
