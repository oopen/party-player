<script lang="ts">
	import { onMount } from 'svelte';
	import './layout.css';
	import favicon from '#lib/assets/favicon.svg';
	import AppErrorFallback from '#lib/components/AppErrorFallback.svelte';
	import type { LayoutProps } from './$types';

	let { children }: LayoutProps = $props();

	function reportUiError(error: unknown) {
		console.error('[party-player] UI error:', error);
	}

	onMount(() => {
		const handleWindowError = (event: ErrorEvent) => {
			console.error('[party-player] uncaught error:', event.error ?? event.message);
		};
		const handleUnhandledRejection = (event: PromiseRejectionEvent) => {
			console.error('[party-player] unhandled rejection:', event.reason);
		};
		window.addEventListener('error', handleWindowError);
		window.addEventListener('unhandledrejection', handleUnhandledRejection);
		return () => {
			window.removeEventListener('error', handleWindowError);
			window.removeEventListener('unhandledrejection', handleUnhandledRejection);
		};
	});
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
</svelte:head>

<svelte:boundary onerror={(error) => reportUiError(error)}>
	{@render children()}

	{#snippet failed(error, reset)}
		<AppErrorFallback
			title="This screen hit a snag"
			message="Something unexpected happened while rendering the interface. Your party and music keep running in the background."
			onRetry={reset}
		/>
	{/snippet}
</svelte:boundary>
