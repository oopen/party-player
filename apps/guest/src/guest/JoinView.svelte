<script lang="ts">
	import { onMount } from 'svelte';
	import { Disc3 } from '@lucide/svelte';
	import { AppHeader, Button, Input, Surface, useI18n } from '@party-player/ui';
	import type { GuestController } from '../lib/guest-state.svelte';

	let { controller }: { controller: GuestController } = $props();
	const i18n = useI18n();
	let formEl = $state<HTMLFormElement | null>(null);

	const approval = $derived(controller.joinPolicy === 'approval_required');
	const closed = $derived(controller.isJoinClosed);
	const joining = $derived(controller.isJoining);
	const hint = $derived(
		closed
			? i18n.t('guest.join.hintClosed')
			: approval
				? i18n.t('guest.join.hintApproval')
				: i18n.t('guest.join.hintOpen')
	);
	const buttonLabel = $derived.by(() => {
		if (joining) {
			if (controller.joinAttempts > 1) return i18n.t('guest.join.retrying');
			return i18n.t('guest.join.joining');
		}
		if (closed) return i18n.t('guest.join.buttonClosed');
		if (approval) return i18n.t('guest.join.buttonApproval');
		return i18n.t('guest.join.button');
	});

	onMount(() => {
		// Opening the invite/QR link lands directly on the name step; focus it for immediate typing.
		const focusName = () => {
			if (closed || joining) return;
			const input = formEl?.querySelector<HTMLInputElement>('input');
			input?.focus({ preventScroll: true });
		};
		focusName();
		const timer = setTimeout(focusName, 0);
		return () => clearTimeout(timer);
	});

	function submit(event: SubmitEvent) {
		event.preventDefault();
		void controller.joinParty(controller.nickname);
	}
</script>

<div class="pp-dvh flex flex-col bg-ink-950">
	<AppHeader partyName={controller.partyName} connection={controller.connection} />
	<main class="pp-safe-x mx-auto flex w-full max-w-lg flex-1 flex-col justify-center gap-5 py-6">
		<Surface class="p-5" tone="panel">
			<div class="flex items-center gap-3">
				<span class="brand-mark" aria-hidden="true">
					<Disc3 class="h-5 w-5" />
				</span>
				<div>
					<p class="text-[11px] font-semibold tracking-[0.16em] text-white/40 uppercase">
						{i18n.t('common.appName')}
					</p>
					<h1 class="text-xl font-bold text-white">{i18n.t('guest.join.title')}</h1>
				</div>
			</div>
			<form class="mt-5 flex flex-col gap-4" onsubmit={submit} bind:this={formEl}>
				<Input
					label={i18n.t('guest.join.nameLabel')}
					placeholder={i18n.t('guest.join.namePlaceholder')}
					bind:value={controller.nickname}
					maxlength={32}
					autocomplete="nickname"
					autocapitalize="words"
					enterkeyhint="go"
					disabled={closed || joining}
					{hint}
				/>
				<Button
					type="submit"
					variant={approval ? 'secondary' : 'primary'}
					size="lg"
					loading={joining}
					disabled={closed || joining}
				>
					{buttonLabel}
				</Button>
			</form>
			<div class="mt-4 text-center">
				<a
					class="inline-flex min-h-11 items-center justify-center rounded-full px-3 text-sm font-semibold text-fuchsia-200 underline-offset-4 hover:underline focus-visible:ring-2 focus-visible:ring-fuchsia-400/80 focus-visible:outline-none"
					href={controller.screenHref}
				>
					{i18n.t('guest.join.tvLink')}
				</a>
			</div>
		</Surface>
	</main>
</div>
