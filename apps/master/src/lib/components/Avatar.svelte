<script lang="ts">
	import { avatarGradientClass, cn } from '@party-player/ui';
	import { initials } from '../ui';

	type AvatarSize = 'xs' | 'sm' | 'md' | 'lg' | 'xl';

	interface Props {
		name: string;
		size?: AvatarSize;
		class?: string;
	}

	let { name, size = 'md', class: className = '' }: Props = $props();

	const SIZES: Record<AvatarSize, string> = {
		xs: 'h-5 w-5 text-[9px]',
		sm: 'h-7 w-7 text-[10px]',
		md: 'h-9 w-9 text-xs',
		lg: 'h-11 w-11 text-sm',
		xl: 'h-14 w-14 text-base'
	};

	const label = $derived(initials(name));
	const tint = $derived(avatarGradientClass(name || 'guest'));
</script>

<span
	class={cn(
		'inline-flex shrink-0 items-center justify-center rounded-full font-bold tracking-wide text-white uppercase shadow-[inset_0_1px_0_rgba(255,255,255,0.28),0_6px_16px_-8px_rgba(0,0,0,0.7)]',
		SIZES[size],
		tint,
		className
	)}
	aria-hidden="true"
>
	{label}
</span>
