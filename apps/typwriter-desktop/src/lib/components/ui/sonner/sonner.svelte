<script lang="ts">
	import { Toaster as Sonner, type ToasterProps as SonnerProps } from "svelte-sonner";
	import { mode } from "mode-watcher";
	import { HugeiconsIcon } from "@hugeicons/svelte";
	import {
		Loading03Icon,
		CheckmarkCircle02Icon,
		MultiplicationSignCircleIcon,
		InformationCircleIcon,
		Alert02Icon,
		Cancel01Icon,
	} from "@hugeicons/core-free-icons";

	let {
		closeButton = true,
		closeButtonAriaLabel = "Dismiss notification",
		...restProps
	}: SonnerProps = $props();
</script>

<Sonner
	theme={mode.current}
	{closeButton}
	{closeButtonAriaLabel}
	class="toaster group"
	style="--normal-bg: var(--color-popover); --normal-text: var(--color-popover-foreground); --normal-border: var(--color-border);"
	{...restProps}
>
	{#snippet loadingIcon()}
		<HugeiconsIcon icon={Loading03Icon} strokeWidth={2} class="size-4 animate-spin" />
	{/snippet}
	{#snippet successIcon()}
		<HugeiconsIcon icon={CheckmarkCircle02Icon} strokeWidth={2} class="size-4" />
	{/snippet}
	{#snippet errorIcon()}
		<HugeiconsIcon icon={MultiplicationSignCircleIcon} strokeWidth={2} class="size-4" />
	{/snippet}
	{#snippet infoIcon()}
		<HugeiconsIcon icon={InformationCircleIcon} strokeWidth={2} class="size-4" />
	{/snippet}
	{#snippet warningIcon()}
		<HugeiconsIcon icon={Alert02Icon} strokeWidth={2} class="size-4" />
	{/snippet}
	{#snippet closeIcon()}
		<HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} class="pointer-events-none size-3" />
	{/snippet}
</Sonner>

<style>
	:global(
		[data-sonner-toaster][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]
			[data-close-button]
	) {
		position: absolute;
		top: 0;
		inset-inline-end: 0;
		inset-inline-start: auto;
		transform: translate(50%, -50%);
		width: 22px;
		height: 22px;
		border: 1px solid color-mix(in srgb, var(--foreground) 18%, transparent);
		border-radius: 9999px;
		background: color-mix(in srgb, var(--popover) 60%, var(--secondary));
		color: var(--muted-foreground);
		box-shadow: 0 2px 8px rgb(0 0 0 / 0.18);
		transition:
			background-color 150ms,
			border-color 150ms,
			color 150ms,
			transform 150ms;
	}

	:global(
		[data-sonner-toaster][dir="rtl"][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]
			[data-close-button]
	) {
		transform: translate(-50%, -50%);
	}

	:global(
		[data-sonner-toaster][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]:hover
			[data-close-button]:hover
	),
	:global(
		[data-sonner-toaster][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]
			[data-close-button]:hover
	) {
		background: var(--secondary);
		border-color: color-mix(in srgb, var(--foreground) 28%, transparent);
		color: var(--foreground);
		transform: translate(50%, -50%) scale(1.06);
	}

	:global(
		[data-sonner-toaster][dir="rtl"][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]:hover
			[data-close-button]:hover
	),
	:global(
		[data-sonner-toaster][dir="rtl"][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]
			[data-close-button]:hover
	) {
		transform: translate(-50%, -50%) scale(1.06);
	}

	:global(
		[data-sonner-toaster][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]
			[data-close-button]:focus-visible
	) {
		outline: none;
		box-shadow: 0 0 0 2px var(--ring);
		color: var(--foreground);
	}

	@media (prefers-reduced-motion: reduce) {
		:global(
			[data-sonner-toaster][data-sonner-theme]
				[data-sonner-toast][data-styled="true"]:hover
				[data-close-button]:hover
		),
		:global(
			[data-sonner-toaster][data-sonner-theme]
				[data-sonner-toast][data-styled="true"]
				[data-close-button]:hover
		) {
			transform: translate(50%, -50%);
		}

		:global(
			[data-sonner-toaster][dir="rtl"][data-sonner-theme]
				[data-sonner-toast][data-styled="true"]:hover
				[data-close-button]:hover
		),
		:global(
			[data-sonner-toaster][dir="rtl"][data-sonner-theme]
				[data-sonner-toast][data-styled="true"]
				[data-close-button]:hover
		) {
			transform: translate(-50%, -50%);
		}
	}
</style>
