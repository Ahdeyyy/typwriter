<script lang="ts">
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { toast } from "svelte-sonner";
  import {
    SparklesIcon,
    ArrowRight02Icon,
    LinkSquare02Icon,
    RefreshIcon,
  } from "@hugeicons/core-free-icons";
  import Icon from "#lib/components/icon.svelte";
  import { Button } from "#lib/components/ui/button/index.ts";
  import * as Drawer from "#lib/components/ui/drawer/index.ts";
  import { Skeleton } from "#lib/components/ui/skeleton/index.ts";
  import { dismissOnBack } from "#lib/back-dismiss.svelte.ts";
  import { scheduleBodyLockRelease } from "#lib/body-lock.ts";
  import { whatsNew } from "#lib/stores/whats-new.svelte.ts";
  import {
    formatVersion,
    isPlaceholderReleaseBody,
    parseReleaseNotes,
    releaseUrlForVersion,
    type ChangeCategory,
  } from "#lib/release-notes.ts";
  import { cn } from "#lib/utils.ts";

  dismissOnBack(() => whatsNew.open, () => whatsNew.dismiss());

  const dateFormat = new Intl.DateTimeFormat(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
  });

  const displayVersion = $derived(formatVersion(whatsNew.version));
  const fromVersion = $derived(
    whatsNew.fromVersion ? formatVersion(whatsNew.fromVersion) : null,
  );
  const publishedDate = $derived.by(() => {
    const raw = whatsNew.notes?.publishedAt;
    if (!raw) return null;
    const d = new Date(raw);
    return Number.isNaN(d.getTime()) ? null : dateFormat.format(d);
  });
  const releaseUrl = $derived(
    whatsNew.notes?.url || releaseUrlForVersion(whatsNew.version),
  );
  const sections = $derived.by(() => {
    const body = whatsNew.notes?.body;
    if (!body || isPlaceholderReleaseBody(body, whatsNew.version)) return [];
    return parseReleaseNotes(body);
  });

  const categoryBadge: Record<ChangeCategory, { classes: string } | null> = {
    added: { classes: "bg-primary/12 text-primary ring-1 ring-primary/20" },
    changed: { classes: "bg-secondary text-secondary-foreground ring-1 ring-border" },
    fixed: { classes: "bg-muted text-foreground/80 ring-1 ring-border/80" },
    removed: { classes: "bg-destructive/12 text-destructive ring-1 ring-destructive/25" },
    other: null,
  };

  function openExternal(url: string) {
    openUrl(url).catch(() => toast.error("Couldn't open the link"));
  }
</script>

<Drawer.Root
  open={whatsNew.open}
  onOpenChange={(open) => {
    if (!open) {
      whatsNew.dismiss();
      scheduleBodyLockRelease();
    }
  }}
>
  <Drawer.Content class="max-h-[85vh]">
    <Drawer.Header class="border-b border-border/80 pb-3 text-left">
      <div class="flex items-start gap-3">
        <div
          class="flex size-9 shrink-0 items-center justify-center rounded-lg bg-primary/12 text-primary ring-1 ring-primary/20"
          aria-hidden="true"
        >
          <Icon icon={SparklesIcon} class="size-5" />
        </div>
        <div class="min-w-0 flex-1">
          <Drawer.Title class="text-base font-semibold text-foreground">
            {whatsNew.mode === "updated"
              ? `Updated to ${displayVersion}`
              : `What's new in ${displayVersion}`}
          </Drawer.Title>
          <Drawer.Description class="mt-0.5 flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
            {#if fromVersion}
              <span class="inline-flex items-center gap-1 font-mono tabular-nums">
                <span>{fromVersion}</span>
                <Icon icon={ArrowRight02Icon} class="size-3" />
                <span class="font-medium text-foreground">{displayVersion}</span>
              </span>
            {:else if displayVersion}
              <span class="font-mono font-medium text-foreground tabular-nums">
                {displayVersion}
              </span>
            {/if}
            {#if publishedDate}
              <span aria-hidden="true">·</span>
              <span>{publishedDate}</span>
            {/if}
            {#if whatsNew.notes?.isNightly}
              <span class="rounded-full bg-muted px-1.5 py-0.5 text-[0.6875rem] font-medium text-muted-foreground">
                Nightly
              </span>
            {/if}
          </Drawer.Description>
        </div>
      </div>
    </Drawer.Header>

    <div class="allow-select min-h-0 flex-1 overflow-y-auto px-4 py-4">
      {#if whatsNew.loading}
        <div class="flex flex-col gap-3" aria-busy="true" aria-label="Loading release notes">
          <Skeleton class="h-4 w-24" />
          <Skeleton class="h-3.5 w-full" />
          <Skeleton class="h-3.5 w-5/6" />
          <Skeleton class="mt-2 h-4 w-20" />
          <Skeleton class="h-3.5 w-11/12" />
          <Skeleton class="h-3.5 w-2/3" />
        </div>
      {:else if sections.length > 0}
        <div class="flex flex-col gap-5">
          {#each sections as section, sIdx (sIdx)}
            <section class="flex flex-col gap-2">
              {#if section.heading}
                <div class="flex items-center gap-2">
                  {#if categoryBadge[section.category]}
                    <span
                      class={cn(
                        "inline-flex items-center rounded-md px-2 py-0.5 text-xs font-semibold tracking-tight",
                        categoryBadge[section.category]?.classes,
                      )}
                    >
                      {section.heading}
                    </span>
                  {:else}
                    <h3 class="text-sm font-semibold text-foreground">
                      {section.heading}
                    </h3>
                  {/if}
                </div>
              {/if}

              <div class="flex flex-col gap-2 text-sm leading-relaxed text-muted-foreground">
                {#each section.blocks as block, bIdx (bIdx)}
                  {#if block.kind === "bullet"}
                    <div class={cn("flex items-start gap-2.5", block.indent > 0 && "pl-4")}>
                      <span
                        class={cn(
                          "mt-2 size-1.5 shrink-0 rounded-full",
                          section.category === "removed"
                            ? "bg-destructive/75"
                            : "bg-muted-foreground/60",
                        )}
                        aria-hidden="true"
                      ></span>
                      <p class="min-w-0 flex-1">
                        {#each block.spans as span, i (i)}
                          {#if span.kind === "strong"}
                            <strong class="font-medium text-foreground">{span.text}</strong>
                          {:else if span.kind === "code"}
                            <code class="rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground">
                              {span.text}
                            </code>
                          {:else if span.kind === "link"}
                            <button
                              type="button"
                              class="inline font-medium text-primary underline decoration-primary/40 underline-offset-2"
                              onclick={() => openExternal(span.href)}
                            >
                              {span.text}
                            </button>
                          {:else}
                            {span.text}
                          {/if}
                        {/each}
                      </p>
                    </div>
                  {:else}
                    <p>
                      {#each block.spans as span, i (i)}
                        {#if span.kind === "strong"}
                          <strong class="font-medium text-foreground">{span.text}</strong>
                        {:else if span.kind === "code"}
                          <code class="rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground">
                            {span.text}
                          </code>
                        {:else if span.kind === "link"}
                          <button
                            type="button"
                            class="inline font-medium text-primary underline decoration-primary/40 underline-offset-2"
                            onclick={() => openExternal(span.href)}
                          >
                            {span.text}
                          </button>
                        {:else}
                          {span.text}
                        {/if}
                      {/each}
                    </p>
                  {/if}
                {/each}
              </div>
            </section>
          {/each}
        </div>
      {:else}
        <div class="flex flex-col items-center gap-3 py-6 text-center">
          <p class="text-sm font-medium text-foreground">
            {whatsNew.error
              ? "Couldn't load release notes"
              : `No release notes found for ${displayVersion}`}
          </p>
          <p class="max-w-xs text-xs leading-relaxed text-muted-foreground">
            {whatsNew.error
              ? "Check your internet connection or view the release directly on GitHub."
              : "Detailed notes for this build aren't published yet. You can check the release page on GitHub for the latest changes."}
          </p>
          {#if whatsNew.error}
            <Button
              variant="secondary"
              size="sm"
              class="gap-1.5"
              onclick={() => void whatsNew.retry()}
            >
              <Icon icon={RefreshIcon} class="size-4" />
              Try again
            </Button>
          {/if}
        </div>
      {/if}
    </div>

    <div
      class="flex flex-col gap-2 border-t border-border/80 px-4 pt-3"
      style="padding-bottom: calc(var(--safe-bottom) + 1rem);"
    >
      <Button class="w-full" onclick={() => whatsNew.dismiss()}>Got it</Button>
      <Button
        variant="ghost"
        size="sm"
        class="w-full gap-1.5 text-muted-foreground"
        onclick={() => openExternal(releaseUrl)}
      >
        View on GitHub
        <Icon icon={LinkSquare02Icon} class="size-4" />
      </Button>
    </div>
  </Drawer.Content>
</Drawer.Root>
