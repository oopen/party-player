import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { tick } from 'svelte';
import Sheet from '../src/lib/components/Sheet.svelte';
import DialogFixture from './DialogFixture.svelte';

describe('overlay primitives', () => {
	it('Dialog traps focus, closes on Escape and restores trigger focus', async () => {
		const user = userEvent.setup();
		const onClose = vi.fn();
		render(DialogFixture, { props: { onDialogClose: onClose } });
		const opener = screen.getByRole('button', { name: 'Open dialog' });
		await user.click(opener);
		await tick();
		const dialog = screen.getByRole('dialog', { name: 'Test dialog' });
		expect(dialog).toHaveAttribute('aria-modal', 'true');
		expect(dialog.contains(document.activeElement)).toBe(true);

		// Tab wraps inside the dialog.
		const firstAction = screen.getByRole('button', { name: 'First action' });
		const secondAction = screen.getByRole('button', { name: 'Second action' });
		secondAction.focus();
		await user.tab();
		expect(dialog.contains(document.activeElement)).toBe(true);

		await user.keyboard('{Escape}');
		await tick();
		expect(onClose).toHaveBeenCalledTimes(1);
		expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
		expect(opener).toHaveFocus();
		expect(firstAction).toBeDefined();
	});

	it('ConfirmDialog focuses cancel by default and invokes callbacks', async () => {
		const user = userEvent.setup();
		const onConfirm = vi.fn();
		const onCancel = vi.fn();
		render(DialogFixture, { props: { onConfirm, onCancel } });
		await user.click(screen.getByRole('button', { name: 'Open confirm' }));
		await tick();
		const dialog = screen.getByRole('dialog', { name: 'Leave this party?' });
		const stay = screen.getByRole('button', { name: 'Stay' });
		expect(dialog).toHaveAttribute('aria-modal', 'true');
		expect(stay).toHaveFocus();
		await user.click(stay);
		await tick();
		expect(onCancel).toHaveBeenCalledTimes(1);
		expect(screen.queryByRole('dialog')).not.toBeInTheDocument();

		await user.click(screen.getByRole('button', { name: 'Open confirm' }));
		await tick();
		await user.click(screen.getByRole('button', { name: 'Leave party' }));
		expect(onConfirm).toHaveBeenCalledTimes(1);
	});

	it('Sheet renders a modal bottom-sheet dialog with safe-area classes', () => {
		render(Sheet, {
			props: {
				open: true,
				title: 'Now playing',
				onClose: () => {}
			}
		});
		const dialog = screen.getByRole('dialog', { name: 'Now playing' });
		expect(dialog).toHaveClass('pp-safe-bottom');
		expect(dialog).toHaveClass('rounded-t-3xl');
	});
});
