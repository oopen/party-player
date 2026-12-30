<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLAttributes } from 'svelte/elements';
	import Surface from './Surface.svelte';

	type Props = Omit<HTMLAttributes<HTMLElement>, 'class' | 'children'> & {
		as?: 'div' | 'section' | 'article' | 'aside' | 'li' | 'main';
		tone?: 'panel' | 'solid' | 'subtle';
		class?: string;
		children?: Snippet;
	};

	let {
		as = 'section',
		tone = 'panel',
		class: className = '',
		children,
		...rest
	}: Props = $props();
</script>

<Surface {as} {tone} class={className} {...rest}>
	{@render children?.()}
</Surface>
