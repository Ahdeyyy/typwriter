<script lang="ts">
  import { untrack, type Snippet } from "svelte";
  import { HugeiconsIcon } from "@hugeicons/svelte";
  import {
    PanelLeftOpenIcon,
    PanelLeftCloseIcon,
    Home01Icon,
    EyeIcon,
    ViewOffSlashIcon,
    LinkSquare01Icon,
  } from "@hugeicons/core-free-icons";
  import * as Sidebar from "#lib/components/ui/sidebar/index.ts";
  import * as Tooltip from "#lib/components/ui/tooltip/index.ts";
  import { Button } from "#lib/components/ui/button/index.ts";
  import WindowControls from "./window-controls.svelte";
  import { platform } from "#lib/stores/platform.svelte.ts";

  type Props = {
    variant?: "workspace" | "minimal" | "home";
    title?: string;
    subtitle?: string;
    previewVisible?: boolean;
    previewPoppedOut?: boolean;
    onTogglePreview?: () => void;
    onPopoutPreview?: () => void;
    onReturnHome?: () => void;
    /** Window-specific controls centred in the titlebar row, in place of the
     *  title. */
    actions?: Snippet;
    /** Leave out the macOS traffic lights, for a window that draws them
     *  itself (the settings window puts them in its full-height sidebar). */
    hideMacControls?: boolean;
  };

  let {
    variant = "minimal",
    title,
    subtitle,
    previewVisible = $bindable(true),
    previewPoppedOut = false,
    onTogglePreview,
    onPopoutPreview,
    onReturnHome,
    actions,
    hideMacControls = false,
  }: Props = $props();

  const sidebarCtx = untrack(() => variant) === "workspace" ? Sidebar.useSidebar() : null;

  const isMac = $derived(platform.isMac);
</script>

<div
  data-tauri-drag-region
  data-slot="titlebar"
  class="relative flex h-9 w-full shrink-0 select-none items-center
         {variant === 'workspace' || variant === 'home'
           ? 'bg-sidebar/95 backdrop-blur-md'
           : 'border-b border-border/70 bg-background/85 backdrop-blur-md'}"
>
  <!-- ─── Left: macOS traffic lights → sidebar toggle ─────────────────── -->
  <div class="flex items-center gap-0.5 pl-2 pr-1">
    {#if isMac && !hideMacControls}
      <WindowControls />
    {/if}

    {#if variant === "workspace" && sidebarCtx}
      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              {...props}
              variant="ghost"
              size="icon"
              aria-label="Toggle sidebar"
              onclick={() => sidebarCtx.toggle()}
              class="size-7 rounded-md text-foreground/65 hover:bg-foreground/10 hover:text-foreground dark:hover:bg-foreground/10"
            >
              {#if sidebarCtx.open}
                <HugeiconsIcon icon={PanelLeftCloseIcon} class="size-4" />
              {:else}
                <HugeiconsIcon icon={PanelLeftOpenIcon} class="size-4" />
              {/if}
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content side="bottom">Toggle sidebar</Tooltip.Content>
      </Tooltip.Root>
    {/if}

    <!-- Home lives here rather than in the sidebar footer: that strip is a
         section switcher, and leaving the workspace isn't a section. -->
    {#if variant === "workspace" && onReturnHome}
      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              {...props}
              variant="ghost"
              size="icon"
              aria-label="Return home"
              onclick={() => onReturnHome?.()}
              class="size-7 rounded-md text-foreground/65 hover:bg-foreground/10 hover:text-foreground dark:hover:bg-foreground/10"
            >
              <HugeiconsIcon icon={Home01Icon} class="size-4" />
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content side="bottom">Home</Tooltip.Content>
      </Tooltip.Root>
    {/if}
  </div>

  <!-- ─── Center: window actions, or workspace + opened folder/file name ─ -->
  {#if actions}
    <div class="absolute left-1/2 top-1/2 flex -translate-x-1/2 -translate-y-1/2 items-center gap-2">
      {@render actions()}
    </div>
  {:else}
  <div
    data-tauri-drag-region
    class="pointer-events-none absolute left-1/2 top-1/2
           flex -translate-x-1/2 -translate-y-1/2 items-center gap-1.5
           rounded-md px-2.5 py-0.5 text-xs tracking-[-0.01em] text-foreground/85"
  >
    {#if title}
      <span class="font-medium text-foreground/90">{title}</span>
    {/if}
    {#if title && subtitle}
      <span class="text-foreground/30">/</span>
    {/if}
    {#if subtitle}
      <span class="max-w-[40vw] truncate text-muted-foreground">{subtitle}</span>
    {/if}
  </div>
  {/if}

  <!-- ─── Spacer fills remaining drag region ──────────────────────────── -->
  <div data-tauri-drag-region class="flex-1"></div>

  <!-- ─── Right: preview toggle + pop-out + (Win/Linux) controls ─────── -->
  <div class="flex h-full items-center gap-0.5 pl-1 {isMac ? 'pr-2' : ''}">
    {#if variant === "workspace"}
      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              {...props}
              variant="ghost"
              size="icon"
              disabled={previewPoppedOut}
              aria-label={previewVisible ? "Hide preview" : "Show preview"}
              onclick={() => onTogglePreview?.()}
              class="size-7 rounded-md hover:bg-foreground/10 hover:text-foreground dark:hover:bg-foreground/10 {previewVisible && !previewPoppedOut ? 'bg-foreground/8 text-foreground' : 'text-foreground/60'}"
            >
              {#if previewVisible && !previewPoppedOut}
                <HugeiconsIcon icon={EyeIcon} class="size-4" />
              {:else}
                <HugeiconsIcon icon={ViewOffSlashIcon} class="size-4" />
              {/if}
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content side="bottom">
          {previewPoppedOut
            ? "Preview is open in another window"
            : previewVisible
              ? "Hide preview"
              : "Show preview"}
        </Tooltip.Content>
      </Tooltip.Root>

      <Tooltip.Root>
        <Tooltip.Trigger>
          {#snippet child({ props })}
            <Button
              {...props}
              variant="ghost"
              size="icon"
              aria-label="Pop out preview to a new window"
              disabled={previewPoppedOut}
              onclick={() => onPopoutPreview?.()}
              class="size-7 rounded-md text-foreground/65 hover:bg-foreground/10 hover:text-foreground dark:hover:bg-foreground/10 {previewPoppedOut ? 'bg-accent text-accent-foreground' : ''}"
            >
              <HugeiconsIcon icon={LinkSquare01Icon} class="size-4" />
            </Button>
          {/snippet}
        </Tooltip.Trigger>
        <Tooltip.Content side="bottom">
          {previewPoppedOut ? "Preview is open in another window" : "Open preview in a new window"}
        </Tooltip.Content>
      </Tooltip.Root>

      <div class={[ isMac && "hidden","mx-1 h-4 w-px bg-border/70"]}></div>
    {/if}

    {#if !isMac}
      <WindowControls />
    {/if}
  </div>
</div>
