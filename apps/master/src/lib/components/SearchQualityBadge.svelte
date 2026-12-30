<script lang="ts">
	import { QualityBadge } from '@party-player/ui';
	import type { QualityInfo } from '../api';

	interface Props {
		quality?: QualityInfo | null;
		loading?: boolean;
		unavailable?: boolean;
		showUnavailable?: boolean;
		compact?: boolean;
		class?: string;
	}

	let {
		quality = null,
		loading = false,
		unavailable = false,
		showUnavailable = true,
		compact = false,
		class: className = ''
	}: Props = $props();
</script>

<QualityBadge {quality} {loading} {unavailable} {showUnavailable} {compact} class={className} />
