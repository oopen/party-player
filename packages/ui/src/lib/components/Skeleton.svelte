<script lang="ts">
	import { cn } from '../utils';

	type Props = {
		class?: string;
	};

	let { class: className = '' }: Props = $props();
</script>

<div class={cn('rounded-2xl bg-white/[0.05]', className)} aria-hidden="true"></div>
