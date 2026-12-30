import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { ToastStore } from '../src/lib/stores/toast.svelte';
import ToastRegion from '../src/lib/components/ToastRegion.svelte';
import VirtualFixture from './VirtualFixture.svelte';

describe('toast store and region', () => {
	beforeEach(() => {
		vi.useFakeTimers();
	});
	afterEach(() => {
		vi.useRealTimers();
	});

	it('caps visible toasts, dedupes by title and auto-dismisses', () => {
		const store = new ToastStore({ maxToasts: 3, timeoutMs: 1000 });
		store.info('One');
		store.success('Two');
		store.warning('Three');
		store.error('Four');
		expect(store.items.map((item) => item.title)).toEqual(['Two', 'Three', 'Four']);
		store.success('two', 'Updated detail');
		expect(store.items.map((item) => item.title)).toEqual(['Three', 'Four', 'two']);
		expect(store.items[store.items.length - 1]?.detail).toBe('Updated detail');
		vi.advanceTimersByTime(1000);
		expect(store.items).toHaveLength(0);
		store.clear();
	});

	it('renders ToastRegion as a live region with dismiss controls', async () => {
		const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
		const store = new ToastStore({ maxToasts: 2, timeoutMs: 0 });
		store.info('First');
		store.error('Second');
		render(ToastRegion, { props: { store, label: 'Notifications' } });
		const region = screen.getByRole('region', { name: 'Notifications' });
		expect(region).toBeInTheDocument();
		expect(screen.getByText('First')).toBeInTheDocument();
		expect(screen.getAllByRole('alert')).toHaveLength(1);
		await user.click(screen.getAllByRole('button', { name: /Dismiss/i })[0]!);
		expect(screen.queryByText('First')).not.toBeInTheDocument();
		expect(store.items).toHaveLength(1);
	});
});

describe('VirtualList', () => {
	it('renders a bounded window with stable keyed rows above the threshold', async () => {
		const items = Array.from({ length: 100 }, (_, index) => ({
			id: `row-${index}`,
			label: `Row ${index}`
		}));
		render(VirtualFixture, { props: { items, itemHeight: 40 } });
		const list = screen.getByRole('list', { name: /List/i });
		expect(list).toBeInTheDocument();
		const rows = screen.getAllByRole('listitem');
		expect(rows.length).toBeGreaterThan(0);
		expect(rows.length).toBeLessThanOrEqual(50);
		expect(screen.getByText('Row 0')).toBeInTheDocument();
	});

	it('renders every item for short lists without virtualization', () => {
		const items = Array.from({ length: 5 }, (_, index) => ({
			id: `row-${index}`,
			label: `Row ${index}`
		}));
		render(VirtualFixture, { props: { items, itemHeight: 40 } });
		expect(screen.getAllByRole('listitem')).toHaveLength(5);
	});
});
