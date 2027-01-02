<script lang="ts">
	import { Switch as SwitchPrimitive } from "bits-ui";
	import { getSettingControl } from "#lib/components/settings/control-context.ts";
	const settingControl = getSettingControl();
	import { cn, type WithoutChildrenOrChild } from "#lib/utils.ts";

	let {
		ref = $bindable(null),
		class: className,
		checked = $bindable(false),
		size = "default",
		...restProps
	}: WithoutChildrenOrChild<SwitchPrimitive.RootProps> & {
		size?: "sm" | "default";
	} = $props();
</script>

<SwitchPrimitive.Root
	bind:ref
	bind:checked
	aria-labelledby={settingControl?.["aria-labelledby"]}
	aria-describedby={settingControl?.["aria-describedby"]}
	data-slot="switch"
	data-size={size}
	class={cn(
		"data-checked:bg-primary data-unchecked:bg-input focus-visible:border-ring focus-visible:ring-ring/30 aria-invalid:ring-destructive/20 dark:aria-invalid:ring-destructive/40 aria-invalid:border-destructive dark:aria-invalid:border-destructive/50 dark:data-unchecked:bg-input/80 shrink-0 cursor-pointer rounded-full border border-transparent shadow-inner focus-visible:ring-2 aria-invalid:ring-2 data-[size=default]:h-[1.1875rem] data-[size=default]:w-[2.0625rem] data-[size=sm]:h-4 data-[size=sm]:w-7 peer group/switch relative inline-flex items-center px-[2px] transition-colors duration-200 ease-(--ease-out) outline-none after:absolute after:-inset-x-3 after:-inset-y-2 data-disabled:cursor-not-allowed data-disabled:opacity-50",
		className
	)}
	{...restProps}
>
	<SwitchPrimitive.Thumb
		data-slot="switch-thumb"
		class="bg-background dark:data-unchecked:bg-foreground dark:data-checked:bg-primary-foreground rounded-full shadow-xs group-data-[size=default]/switch:size-[0.9375rem] group-data-[size=sm]/switch:size-3 group-data-[size=default]/switch:data-checked:translate-x-[0.875rem] group-data-[size=sm]/switch:data-checked:translate-x-3 group-data-[size=default]/switch:data-unchecked:translate-x-0 group-data-[size=sm]/switch:data-unchecked:translate-x-0 pointer-events-none block ring-0 transition-transform duration-220 ease-(--ease-spring-bounce) rtl:data-[state=checked]:translate-x-[calc(-100%)]"
	/>
</SwitchPrimitive.Root>
