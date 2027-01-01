<script lang="ts">
	import { Toaster as Sonner, type ToasterProps as SonnerProps } from "svelte-sonner";
	import { mode } from "mode-watcher";
	import {
		Loading03Icon,
		CheckmarkCircle02Icon,
		CancelCircleIcon,
		InformationCircleIcon,
		Alert02Icon,
		Cancel01Icon,
	} from "@hugeicons/core-free-icons";
	import Icon from "#lib/components/icon.svelte";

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
		<Icon icon={Loading03Icon} class="size-5 animate-spin" />
	{/snippet}
	{#snippet successIcon()}
		<Icon icon={CheckmarkCircle02Icon} class="size-5" />
	{/snippet}
	{#snippet errorIcon()}
		<Icon icon={CancelCircleIcon} class="size-5" />
	{/snippet}
	{#snippet infoIcon()}
		<Icon icon={InformationCircleIcon} class="size-5" />
	{/snippet}
	{#snippet warningIcon()}
		<Icon icon={Alert02Icon} class="size-5" />
	{/snippet}
	{#snippet closeIcon()}
		<Icon icon={Cancel01Icon} class="pointer-events-none size-3.5" />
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
		transform: translate(45%, -45%);
		width: 26px;
		height: 26px;
		border: 1px solid color-mix(in srgb, var(--foreground) 18%, transparent);
		border-radius: 9999px;
		background: color-mix(in srgb, var(--popover) 60%, var(--secondary));
		color: var(--muted-foreground);
		box-shadow: 0 2px 8px rgb(0 0 0 / 0.2);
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
		transform: translate(-45%, -45%);
	}

	:global(
		[data-sonner-toaster][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]:hover
			[data-close-button]:hover
	),
	:global(
		[data-sonner-toaster][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]
			[data-close-button]:active
	) {
		background: var(--secondary);
		border-color: color-mix(in srgb, var(--foreground) 28%, transparent);
		color: var(--foreground);
		transform: translate(45%, -45%) scale(0.95);
	}

	:global(
		[data-sonner-toaster][dir="rtl"][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]:hover
			[data-close-button]:hover
	),
	:global(
		[data-sonner-toaster][dir="rtl"][data-sonner-theme]
			[data-sonner-toast][data-styled="true"]
			[data-close-button]:active
	) {
		transform: translate(-45%, -45%) scale(0.95);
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
</style>
