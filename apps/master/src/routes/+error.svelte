<script lang="ts">
	import { page } from '$app/state';
	import AppErrorFallback from '#lib/components/AppErrorFallback.svelte';
	import type { ErrorProps } from './$types';

	let { error }: ErrorProps = $props();

	const title = $derived(page.status === 404 ? 'Screen not found' : 'This screen hit a snag');
	const message = $derived.by(() => {
		const status = page.status;
		const raw = error?.message?.trim() ?? '';
		if (status === 404 || /not found/i.test(raw)) {
			return 'This screen could not be found. It may have moved, or the link may be incomplete.';
		}
		if (!raw || /internal error|500|unexpected server error/i.test(raw)) {
			return 'Something went wrong while opening this screen. Reload the interface or go back to keep the party going.';
		}
		return raw.length > 160 ? `${raw.slice(0, 157)}…` : raw;
	});

	function goBack() {
		if (typeof window === 'undefined') return;
		if (window.history.length > 1) window.history.back();
		else window.location.assign('/');
	}
</script>

<AppErrorFallback {title} {message} onBack={goBack} />
