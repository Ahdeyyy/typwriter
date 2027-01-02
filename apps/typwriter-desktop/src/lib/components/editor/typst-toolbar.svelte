<script lang="ts">
  import { HugeiconsIcon, type IconSvgElement } from "@hugeicons/svelte";
  import {
    TextBoldIcon,
    TextItalicIcon,
    TextStrikethroughIcon,
    CodeIcon,
    Heading01Icon,
    ArrowDown01Icon,
    LeftToRightListBulletIcon,
    LeftToRightListNumberIcon,
    SourceCodeSquareIcon,
    Link01Icon,
    Image01Icon,
    Table01Icon,
    MathIcon,
  } from "@hugeicons/core-free-icons";
  import * as Tooltip from "#lib/components/ui/tooltip/index.ts";
  import * as DropdownMenu from "#lib/components/ui/dropdown-menu/index.ts";
  import { Button } from "#lib/components/ui/button/index.ts";
  import { editorSearch } from "#lib/stores/editor-search.svelte.ts";
  import { editorFormat } from "#lib/stores/editor-format.svelte.ts";
  import {
    toggleBold,
    toggleItalic,
    toggleRawInline,
    toggleStrikethrough,
    setHeadingLevel,
    toggleBulletList,
    toggleNumberedList,
    insertCodeBlock,
    insertImage,
    insertLink,
    insertTable,
  } from "#lib/typst-codemirror-lang/index.ts";
  import { shortcutLabel } from "#lib/keybindings/index.ts";
  import { ui } from "#lib/stores/ui.svelte.ts";
  import type { EditorView } from "@codemirror/view";

  type Cmd = (view: EditorView) => boolean;

  type Action = {
    label: string;
    /** Keybinding command id — the tooltip shows whatever it's bound to now,
     *  so a rebind in settings is reflected here without touching this list. */
    command?: string;
    icon: IconSvgElement;
    run: Cmd;
    active?: () => boolean;
  };

  function dispatch(run: Cmd) {
    const view = editorSearch.getActiveView();
    if (!view) return;
    run(view);
    editorFormat.refresh(view);
    view.focus();
  }

  const HEADING_LABELS = [
    "Normal text",
    "Heading 1",
    "Heading 2",
    "Heading 3",
    "Heading 4",
    "Heading 5",
    "Heading 6",
  ];
  const headingLabel = $derived(
    HEADING_LABELS[editorFormat.headingLevel] ?? "Normal text",
  );

  const marks: Action[] = [
    { label: "Bold", command: "typst.toggleBold", icon: TextBoldIcon, run: toggleBold, active: () => editorFormat.bold },
    { label: "Italic", command: "typst.toggleItalic", icon: TextItalicIcon, run: toggleItalic, active: () => editorFormat.italic },
    { label: "Inline code", command: "typst.toggleRawInline", icon: CodeIcon, run: toggleRawInline, active: () => editorFormat.rawInline },
    { label: "Strikethrough", icon: TextStrikethroughIcon, run: toggleStrikethrough },
  ];

  const lists: Action[] = [
    { label: "Bulleted list", icon: LeftToRightListBulletIcon, run: toggleBulletList, active: () => editorFormat.bulletList },
    { label: "Numbered list", icon: LeftToRightListNumberIcon, run: toggleNumberedList, active: () => editorFormat.numberedList },
  ];

  const inserts: Action[] = [
    { label: "Code block", icon: SourceCodeSquareIcon, run: insertCodeBlock },
    { label: "Link", icon: Link01Icon, run: insertLink },
    { label: "Image", icon: Image01Icon, run: insertImage },
    { label: "Table", icon: Table01Icon, run: insertTable },
    {
      label: "Symbol",
      command: "typst.insertSymbol",
      icon: MathIcon,
      // Opens the picker rather than inserting: which text is
      // correct depends on whether the caret is inside `$…$`.
      run: () => {
        ui.symbolPickerOpen = true;
        return true;
      },
    },
  ];
</script>

{#snippet toolButton(action: Action)}
  {const isActive = $derived(action.active?.() ?? false)}
  {const shortcut = $derived(action.command ? shortcutLabel(action.command) : undefined)}
  <Tooltip.Root>
    <Tooltip.Trigger>
      {#snippet child({ props })}
        <Button
          {...props}
          variant="ghost"
          size="icon-sm"
          class={isActive ? "tb-btn tb-btn-active" : "tb-btn"}
          onclick={() => dispatch(action.run)}
          aria-label={action.label}
          aria-pressed={action.active ? isActive : undefined}
        >
          <HugeiconsIcon icon={action.icon} class="size-4.5" />
        </Button>
      {/snippet}
    </Tooltip.Trigger>
    <Tooltip.Content side="bottom">
      {action.label}{#if shortcut}<span class="ml-2 opacity-60">{shortcut}</span
        >{/if}
    </Tooltip.Content>
  </Tooltip.Root>
{/snippet}

<div class="typst-toolbar" role="toolbar" aria-label="Typst formatting">
  <!-- Paragraph / heading style -->
  <DropdownMenu.Root>
    <DropdownMenu.Trigger>
      {#snippet child({ props })}
        <Button
          {...props}
          variant="ghost"
          size="sm"
          class="tb-heading"
          aria-label="Paragraph style"
        >
          <HugeiconsIcon icon={Heading01Icon} class="size-4.5" />
          <span class="tb-heading-label">{headingLabel}</span>
          <HugeiconsIcon icon={ArrowDown01Icon} class="size-3.5" />
        </Button>
      {/snippet}
    </DropdownMenu.Trigger>
    <DropdownMenu.Content align="start" class="tb-heading-menu">
      {#each HEADING_LABELS as label, level (level)}
        <DropdownMenu.Item
          onSelect={() => dispatch(setHeadingLevel(level))}
          class={editorFormat.headingLevel === level ? "tb-heading-item-active" : ""}
        >
          <span class={`tb-h-preview tb-h-${level}`}>{label}</span>
        </DropdownMenu.Item>
      {/each}
    </DropdownMenu.Content>
  </DropdownMenu.Root>

  <span class="separator" aria-hidden="true"></span>

  {#each marks as action (action.label)}
    {@render toolButton(action)}
  {/each}

  <span class="separator" aria-hidden="true"></span>

  {#each lists as action (action.label)}
    {@render toolButton(action)}
  {/each}

  <span class="separator" aria-hidden="true"></span>

  {#each inserts as action (action.label)}
    {@render toolButton(action)}
  {/each}
</div>

<style>
  .typst-toolbar {
    display: flex;
    align-items: center;
    gap: 2px;
    height: 2.25rem;
    flex-shrink: 0;
    padding: 0 0.5rem;
    background-color: var(--background);
    border-bottom: 1px solid color-mix(in srgb, var(--border) 55%, transparent);
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: thin;
  }

  .typst-toolbar::-webkit-scrollbar {
    height: 0.25rem;
  }

  .typst-toolbar::-webkit-scrollbar-thumb {
    background-color: color-mix(in srgb, var(--foreground) 20%, transparent);
    border-radius: 2px;
  }

  .typst-toolbar :global(.tb-btn),
  .typst-toolbar :global(.tb-heading),
  .typst-toolbar .separator {
    flex-shrink: 0;
  }

  :global(.tb-btn) {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 1.875rem;
    height: 1.625rem;
    border-radius: 0.375rem;
    border: none;
    background: transparent;
    color: color-mix(in srgb, var(--foreground) 68%, transparent);
    cursor: pointer;
    transition:
      background-color 140ms var(--ease-out),
      color 140ms var(--ease-out),
      box-shadow 140ms var(--ease-out),
      transform 110ms var(--ease-out);
  }

  :global(.tb-btn:hover) {
    background-color: color-mix(in srgb, var(--foreground) 7%, transparent);
    color: var(--foreground);
  }

  :global(.tb-btn:active) {
    background-color: color-mix(in srgb, var(--foreground) 12%, transparent);
    transform: scale(0.94);
  }

  /* Active (toggled-on) state — subtle pill highlight. */
  :global(.tb-btn-active),
  :global(.tb-btn-active:active) {
    background-color: color-mix(in srgb, var(--primary) 14%, transparent);
    color: var(--primary);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--primary) 22%, transparent);
  }

  :global(.tb-btn-active:hover) {
    background-color: color-mix(in srgb, var(--primary) 22%, transparent);
    color: var(--primary);
  }

  /* Heading dropdown trigger */
  :global(.tb-heading) {
    height: 1.625rem;
    padding: 0 0.5rem;
    gap: 0.25rem;
    border-radius: 0.375rem;
    color: color-mix(in srgb, var(--foreground) 78%, transparent);
  }

  .tb-heading-label {
    font-size: 0.75rem;
    min-width: 4rem;
    text-align: left;
  }

  /* Heading preview labels in the menu scale with their level. */
  .tb-h-preview {
    line-height: 1.2;
  }
  .tb-h-0 {
    font-weight: 400;
  }
  .tb-h-1 {
    font-size: 1.15rem;
    font-weight: 700;
  }
  .tb-h-2 {
    font-size: 1.05rem;
    font-weight: 700;
  }
  .tb-h-3 {
    font-size: 1rem;
    font-weight: 600;
  }
  .tb-h-4 {
    font-size: 0.95rem;
    font-weight: 600;
  }
  .tb-h-5 {
    font-size: 0.9rem;
    font-weight: 600;
  }
  .tb-h-6 {
    font-size: 0.85rem;
    font-weight: 600;
  }

  :global(.tb-heading-item-active) {
    background-color: color-mix(in srgb, var(--primary) 12%, transparent);
  }

  .separator {
    display: inline-block;
    width: 1px;
    height: 0.875rem;
    margin: 0 0.3125rem;
    background-color: color-mix(in srgb, var(--border) 65%, transparent);
  }

  @media (prefers-reduced-motion: reduce) {
    :global(.tb-btn:active) {
      transform: none;
    }
  }
</style>
