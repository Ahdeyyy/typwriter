<script lang="ts">
  import { Switch } from "#lib/components/ui/switch/index.ts";
  import { Button } from "#lib/components/ui/button/index.ts";
  import SettingGroup from "../setting-group.svelte";
  import SettingRow from "../setting-row.svelte";
  import SliderControl from "../slider-control.svelte";
  import { settings } from "#lib/stores/settings.svelte.ts";
  import type { PreviewRenderer } from "#lib/types.ts";

  const RENDERERS: { id: PreviewRenderer; label: string }[] = [
    { id: "png", label: "PNG" },
    { id: "svg", label: "SVG" },
  ];
</script>

<SettingGroup
  title="Preview"
  description="Defaults applied each time you open a workspace."
  keywords={["render", "rendered document", "pdf view", "pane", "svg", "png"]}
>
  <div class="settings-card flex flex-col">
    <SettingRow
      label
      title="Show preview pane on open"
      description="Start the workspace with the preview pane visible."
      keywords={["visible", "hide preview", "split"]}
    >
      {#snippet control()}
        <Switch
          checked={settings.defaultPreviewVisible}
          onCheckedChange={(v) => settings.setDefaultPreviewVisible(v)}
        />
      {/snippet}
    </SettingRow>

    <SettingRow
      title="Preview renderer"
      description="PNG is fastest for dense pages; SVG stays crisp at any zoom and enables element animations in presentations."
      keywords={["svg", "png", "vector", "raster", "renderer", "animation"]}
    >
      {#snippet control()}
        <div
          class="inline-flex items-center rounded-md border border-border bg-muted/40 p-0.5"
          role="group"
          aria-label="Preview renderer"
        >
          {#each RENDERERS as opt (opt.id)}
            <Button
              variant={settings.previewRenderer === opt.id ? "secondary" : "ghost"}
              size="sm"
              class="h-7 px-2.5 text-xs"
              aria-pressed={settings.previewRenderer === opt.id}
              onclick={() => settings.setPreviewRenderer(opt.id)}
            >
              {opt.label}
            </Button>
          {/each}
        </div>
      {/snippet}
    </SettingRow>

    <SettingRow
      title="Default zoom"
      description="Initial zoom applied to the preview on each launch."
      keywords={["scale", "magnification", "percent"]}
    >
      {#snippet control()}
        <SliderControl
          min={0.5}
          max={4}
          step={0.25}
          value={settings.defaultPreviewZoom}
          onchange={(v) => settings.setDefaultPreviewZoom(v)}
          readout="{Math.round(settings.defaultPreviewZoom * 100)}%"
        />
      {/snippet}
    </SettingRow>
  </div>
</SettingGroup>
