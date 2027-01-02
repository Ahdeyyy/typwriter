// The catalog of things the command palette can run.
//
// Distinct from `#lib/keybindings/registry.ts`, which answers "what keystroke
// is this bound to". This answers "what happens when you pick it". The two are
// linked by `shortcut`: a command naming a keybinding id shows whatever that id
// is currently bound to, so a rebind in settings is reflected here without
// touching this file.
//
// Actions that live in component scope (toggling the preview pane, leaving the
// workspace) arrive through `CommandContext` rather than being reached for
// globally, which keeps this list unit-testable with a stub context.

import type { EditorView } from '@codemirror/view';

import { editor } from '#lib/stores/editor.svelte.ts';
import { editorSearch } from '#lib/stores/editor-search.svelte.ts';
import { editorFormat } from '#lib/stores/editor-format.svelte.ts';
import { preview } from '#lib/stores/preview.svelte.ts';
import { settings } from '#lib/stores/settings.svelte.ts';
import { workspace } from '#lib/stores/workspace.svelte.ts';
import { ui } from '#lib/stores/ui.svelte.ts';
import { snippets } from '#lib/stores/snippets.svelte.ts';
import { extensions } from '#lib/stores/extensions.svelte.ts';
import { platform } from '#lib/stores/platform.svelte.ts';
import { formatChord, normalizeChord } from '#lib/keybindings/keys.ts';
import { openSettingsWindow } from '#lib/windows.ts';
import { logError } from '#lib/logger.ts';
import { chooseDocument } from '#lib/services/document-opening.ts';
import {
    insertCodeBlock,
    insertImage,
    insertLink,
    insertTable,
    setHeadingLevel,
    toggleBold,
    toggleBulletList,
    toggleItalic,
    toggleNumberedList,
    toggleRawInline,
    toggleStrikethrough,
} from '#lib/typst-codemirror-lang/index.ts';

/** Groups are rendered as headers in the palette, in this order. */
export const COMMAND_GROUPS = [
    'File',
    'Edit',
    'Format',
    'Extensions',
    'Go',
    'View',
    'Preview',
    'Application',
] as const;

export type CommandGroup = (typeof COMMAND_GROUPS)[number];

export interface AppCommand {
    id: string;
    title: string;
    group: CommandGroup;
    /** Extra words the palette matches against but does not display. */
    keywords?: string[];
    /** Keybinding command id, for the shortcut hint. */
    shortcut?: string;
    /** Pre-formatted display shortcut for dynamic commands (e.g. extensions)
     *  that are not registered in the static `KEY_COMMANDS` table. */
    shortcutDisplay?: string;
    /** When present and false the row is shown greyed out and cannot run. */
    enabled?: () => boolean;
    run: () => void | Promise<void>;
}

/** Component-scoped actions the palette cannot reach on its own. */
export interface CommandContext {
    toggleSidebar(): void;
    togglePreview(): void;
    popoutPreview(): void;
    startPresentation(): void;
    returnHome(): void;
}

/** Run a CodeMirror command against the focused editor, as the toolbar does. */
function inEditor(run: (view: EditorView) => boolean): () => void {
    return () => {
        const view = editorSearch.getActiveView();
        if (!view) return;
        run(view);
        editorFormat.refresh(view);
        view.focus();
    };
}

/** A .typ buffer is focused — what the markup commands need. */
function hasTypstBuffer(): boolean {
    const tab = editor.activeTab;
    return !!tab && tab.viewMode === 'text' && tab.relPath.endsWith('.typ');
}

function hasTextBuffer(): boolean {
    const tab = editor.activeTab;
    return !!tab && tab.viewMode === 'text';
}

export function buildCommands(ctx: CommandContext): AppCommand[] {
    const commands: AppCommand[] = [
        {
            id: 'application.screenReaderMode',
            title: settings.screenReaderMode ? 'Turn off screen reader mode' : 'Turn on screen reader mode',
            group: 'Application',
            shortcut: 'global.toggleScreenReaderMode',
            keywords: ['accessibility', 'NVDA', 'keyboard', 'tab focus'],
            run: () => settings.setScreenReaderMode(!settings.screenReaderMode),
        },
        {
            id: 'file.openDocument',
            title: 'Open Typst document…',
            group: 'File',
            shortcut: 'global.openDocument',
            keywords: ['standalone', 'file'],
            run: chooseDocument,
        },
        // ── File ────────────────────────────────────────────────────────────
        {
            id: 'file.save',
            title: 'Save file',
            group: 'File',
            shortcut: 'editor.save',
            enabled: hasTextBuffer,
            run: () => {
                editor.saveCurrentFile().mapErr((err) => logError('palette save failed:', err));
            },
        },
        {
            id: 'file.saveAll',
            title: 'Save all files',
            group: 'File',
            keywords: ['flush', 'write'],
            enabled: () => editor.tabs.some((tab) => tab.hasUnsavedChanges),
            run: () => void editor.flushAllTabs(),
        },
        {
            id: 'file.close',
            title: 'Close file',
            group: 'File',
            enabled: () => !!editor.activeTabId,
            run: () => {
                if (editor.activeTabId) {
                    void editor.closeTab(editor.activeTabId).then(() => {
                        workspace.activeFilePath = editor.activeTab?.relPath ?? null;
                    });
                }
            },
        },
        {
            id: 'file.closeOthers',
            title: 'Close other files',
            group: 'File',
            enabled: () => editor.tabs.length > 1,
            run: () => {
                if (editor.activeTabId) {
                    void editor.closeOtherTabs(editor.activeTabId).then(() => {
                        workspace.activeFilePath = editor.activeTab?.relPath ?? null;
                    });
                }
            },
        },
        {
            id: 'file.setMain',
            title: 'Set as main file',
            group: 'File',
            keywords: ['entry', 'root', 'compile target'],
            enabled: () => !workspace.isStandalone && hasTypstBuffer() && workspace.mainFile !== workspace.activeFilePath,
            run: () => {
                const path = workspace.activeFilePath;
                if (!path) return;
                workspace
                    .setMainFileAction(path)
                    .mapErr((err) => logError('palette set main file failed:', err));
            },
        },
        {
            id: 'file.editSnippets',
            title: 'Edit project snippets…',
            group: 'File',
            keywords: ['template', 'boilerplate', 'scaffold'],
            enabled: () => !!workspace.rootPath && !workspace.isStandalone,
            run: async () => {
                // Writes the current project set first, so opening the file
                // never lands on a missing path or stale content.
                const relPath = await snippets.ensureProjectFile();
                if (!relPath) return;
                workspace
                    .openFile(relPath)
                    .mapErr((err) => logError('palette open snippets failed:', err));
            },
        },
        {
            id: 'file.reloadSnippets',
            title: 'Reload project snippets',
            group: 'File',
            keywords: ['template', 'refresh'],
            enabled: () => !!workspace.rootPath && !workspace.isStandalone,
            run: () => void snippets.refresh(),
        },
        {
            id: 'file.reloadFromDisk',
            title: 'Reload all files from disk',
            group: 'File',
            keywords: ['revert', 'discard'],
            run: () => void editor.reloadAllTabsFromDisk(),
        },

        // ── Edit ────────────────────────────────────────────────────────────
        {
            id: 'edit.find',
            title: 'Find in file',
            group: 'Edit',
            shortcut: 'editor.find',
            enabled: hasTextBuffer,
            run: () => editorSearch.openPanel(false),
        },
        {
            id: 'edit.replace',
            title: 'Find and replace in file',
            group: 'Edit',
            shortcut: 'editor.replace',
            enabled: hasTextBuffer,
            run: () => editorSearch.openPanel(true),
        },
        {
            id: 'edit.format',
            title: 'Format document',
            group: 'Edit',
            keywords: ['typstyle', 'pretty', 'tidy'],
            shortcut: 'editor.format',
            enabled: hasTypstBuffer,
            run: () => {
                editor.formatActiveFile().mapErr((err) => logError('palette format failed:', err));
            },
        },

        // ── Format (Typst markup) ───────────────────────────────────────────
        {
            id: 'format.bold',
            title: 'Toggle bold',
            group: 'Format',
            shortcut: 'typst.toggleBold',
            enabled: hasTypstBuffer,
            run: inEditor(toggleBold),
        },
        {
            id: 'format.italic',
            title: 'Toggle italic',
            group: 'Format',
            shortcut: 'typst.toggleItalic',
            enabled: hasTypstBuffer,
            run: inEditor(toggleItalic),
        },
        {
            id: 'format.strikethrough',
            title: 'Toggle strikethrough',
            group: 'Format',
            enabled: hasTypstBuffer,
            run: inEditor(toggleStrikethrough),
        },
        {
            id: 'format.rawInline',
            title: 'Toggle inline code',
            group: 'Format',
            keywords: ['raw', 'monospace'],
            shortcut: 'typst.toggleRawInline',
            enabled: hasTypstBuffer,
            run: inEditor(toggleRawInline),
        },
        {
            id: 'format.bulletList',
            title: 'Toggle bullet list',
            group: 'Format',
            keywords: ['unordered'],
            enabled: hasTypstBuffer,
            run: inEditor(toggleBulletList),
        },
        {
            id: 'format.numberedList',
            title: 'Toggle numbered list',
            group: 'Format',
            keywords: ['ordered', 'enum'],
            enabled: hasTypstBuffer,
            run: inEditor(toggleNumberedList),
        },
        {
            id: 'format.codeBlock',
            title: 'Insert code block',
            group: 'Format',
            keywords: ['fence', 'raw'],
            enabled: hasTypstBuffer,
            run: inEditor(insertCodeBlock),
        },
        {
            id: 'format.link',
            title: 'Insert link',
            group: 'Format',
            keywords: ['url', 'href'],
            enabled: hasTypstBuffer,
            run: inEditor(insertLink),
        },
        {
            id: 'format.image',
            title: 'Insert image',
            group: 'Format',
            keywords: ['figure', 'picture'],
            enabled: hasTypstBuffer,
            run: inEditor(insertImage),
        },
        {
            id: 'format.symbol',
            title: 'Insert symbol…',
            group: 'Format',
            keywords: ['math', 'greek', 'arrow', 'operator', 'unicode', 'character'],
            shortcut: 'typst.insertSymbol',
            enabled: hasTypstBuffer,
            run: () => {
                ui.symbolPickerOpen = true;
            },
        },
        {
            id: 'format.table',
            title: 'Insert table',
            group: 'Format',
            keywords: ['grid'],
            enabled: hasTypstBuffer,
            run: inEditor(insertTable),
        },

        // ── Go ──────────────────────────────────────────────────────────────
        {
            id: 'go.file',
            title: 'Go to file…',
            group: 'Go',
            keywords: ['open', 'quick', 'switcher'],
            shortcut: 'global.quickOpen',
            run: () => ui.openPalette('files'),
        },
        {
            id: 'go.heading',
            title: 'Go to heading…',
            group: 'Go',
            keywords: ['outline', 'section', 'symbol'],
            enabled: hasTypstBuffer,
            run: () => ui.openPalette('outline'),
        },

        // ── View ────────────────────────────────────────────────────────────
        {
            id: 'view.toggleSidebar',
            title: 'Toggle sidebar',
            group: 'View',
            shortcut: 'global.toggleSidebar',
            run: () => ctx.toggleSidebar(),
        },
        {
            id: 'view.files',
            title: 'Show files',
            group: 'View',
            keywords: ['explorer', 'tree'],
            run: () => ui.showSection('files'),
        },
        {
            id: 'view.search',
            title: 'Search across the project',
            group: 'View',
            keywords: ['find in files', 'grep', 'replace everywhere', 'rename'],
            enabled: () => !workspace.isStandalone,
            run: () => ui.showSection('search'),
        },
        {
            id: 'view.outline',
            title: 'Show outline',
            group: 'View',
            keywords: ['headings', 'toc', 'contents'],
            run: () => ui.showSection('outline'),
        },
        {
            id: 'view.diagnostics',
            title: 'Show diagnostics',
            group: 'View',
            keywords: ['errors', 'warnings', 'problems'],
            run: () => ui.showSection('diagnostics'),
        },
        {
            id: 'view.grammar',
            title: 'Show grammar',
            group: 'View',
            keywords: ['spelling', 'lint', 'harper'],
            run: () => ui.showSection('grammar'),
        },
        {
            id: 'view.history',
            title: 'Show history',
            group: 'View',
            keywords: ['vcs', 'snapshots', 'restore'],
            enabled: () => !workspace.isStandalone,
            run: () => ui.showSection('history'),
        },
        {
            id: 'view.focusMode',
            title: 'Toggle focus mode',
            group: 'View',
            keywords: ['zen', 'distraction free', 'dim', 'concentrate'],
            run: () => settings.setFocusMode(!settings.focusMode),
        },
        {
            id: 'view.typewriter',
            title: 'Toggle typewriter scrolling',
            group: 'View',
            keywords: ['centre', 'center', 'caret', 'scroll'],
            run: () => settings.setTypewriterScrolling(!settings.typewriterScrolling),
        },
        {
            id: 'view.wordWrap',
            title: 'Toggle word wrap',
            group: 'View',
            run: () => settings.setWordWrap(!settings.wordWrap),
        },
        {
            id: 'view.lineNumbers',
            title: 'Toggle line numbers',
            group: 'View',
            run: () => settings.setShowLineNumbers(!settings.showLineNumbers),
        },

        // ── Preview ─────────────────────────────────────────────────────────
        {
            id: 'preview.toggle',
            title: 'Toggle preview pane',
            group: 'Preview',
            run: () => ctx.togglePreview(),
        },
        {
            id: 'preview.popout',
            title: 'Open preview in a new window',
            group: 'Preview',
            keywords: ['detach', 'popout'],
            run: () => ctx.popoutPreview(),
        },
        {
            id: 'preview.present',
            title: 'Start presentation mode',
            group: 'Preview',
            keywords: ['slides', 'fullscreen', 'projector'],
            run: () => ctx.startPresentation(),
        },
        {
            id: 'preview.zoomIn',
            title: 'Zoom in preview',
            group: 'Preview',
            run: () => void preview.zoomIn(),
        },
        {
            id: 'preview.zoomOut',
            title: 'Zoom out preview',
            group: 'Preview',
            run: () => void preview.zoomOut(),
        },
        {
            id: 'preview.togglePaginated',
            title: 'Toggle paginated preview',
            group: 'Preview',
            keywords: ['continuous', 'scroll'],
            run: () => preview.togglePaginated(),
        },

        // ── Application ─────────────────────────────────────────────────────
        {
            id: 'app.browsePackages',
            title: 'Browse Typst packages…',
            group: 'Application',
            keywords: ['universe', 'registry', 'import', 'library', 'preview'],
            enabled: hasTypstBuffer,
            run: () => {
                ui.packageBrowserOpen = true;
            },
        },
        {
            id: 'app.manageSnippets',
            title: 'Manage snippets…',
            group: 'Application',
            keywords: ['template', 'boilerplate', 'scaffold', 'edit snippets'],
            run: () => void openSettingsWindow('snippets'),
        },
        {
            id: 'app.manageExtensions',
            title: 'Manage extensions…',
            group: 'Application',
            keywords: ['plugins', 'addons', 'latex', 'markdown', 'powertyp', 'slides', 'animations'],
            run: () => void openSettingsWindow('extensions'),
        },
        {
            id: 'app.reloadExtensions',
            title: 'Reload extensions',
            group: 'Extensions',
            keywords: ['plugins', 'refresh', 'rescan'],
            run: () => void extensions.reload(),
        },
        {
            id: 'app.settings',
            title: 'Open settings',
            group: 'Application',
            keywords: ['preferences', 'options', 'config'],
            run: () => void openSettingsWindow(),
        },
        {
            id: 'app.home',
            title: 'Close document or workspace and return home',
            group: 'Application',
            keywords: ['leave', 'exit', 'project'],
            run: () => ctx.returnHome(),
        },
    ];

    // Heading levels are mechanical — generating them keeps the list above
    // readable and guarantees the seven rows stay identically worded.
    commands.push({
        id: 'format.heading0',
        title: 'Set normal text',
        group: 'Format',
        keywords: ['paragraph', 'body'],
        enabled: hasTypstBuffer,
        run: inEditor(setHeadingLevel(0)),
    });
    for (let level = 1; level <= 6; level++) {
        commands.push({
            id: `format.heading${level}`,
            title: `Set heading ${level}`,
            group: 'Format',
            keywords: ['title', 'section'],
            enabled: hasTypstBuffer,
            run: inEditor(setHeadingLevel(level)),
        });
    }

    // Active extension commands (namespaced `ext.<ext_id>.<cmd_id>`).
    for (const { ext, cmd, fullId } of extensions.commands) {
        const enabled =
            cmd.when === 'always'
                ? undefined
                : cmd.when === 'text-editor'
                  ? hasTextBuffer
                  : hasTypstBuffer;
        const normalized = cmd.default_shortcut ? normalizeChord(cmd.default_shortcut) : null;
        commands.push({
            id: fullId,
            title: cmd.title,
            group: 'Extensions',
            keywords: [ext.name, ext.id, ...cmd.keywords],
            shortcutDisplay: normalized ? formatChord(normalized, platform.isMac) : undefined,
            enabled,
            run: () => void extensions.runCommand(ext.id, cmd.id, editorSearch.getActiveView()),
        });
    }

    return commands;
}
