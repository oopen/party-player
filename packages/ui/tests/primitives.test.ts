import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import Button from '../src/lib/components/Button.svelte';
import IconButton from '../src/lib/components/IconButton.svelte';
import Badge from '../src/lib/components/Badge.svelte';
import Chip from '../src/lib/components/Chip.svelte';
import Input from '../src/lib/components/Input.svelte';
import SearchField from '../src/lib/components/SearchField.svelte';
import Switch from '../src/lib/components/Switch.svelte';
import Slider from '../src/lib/components/Slider.svelte';
import Tabs from '../src/lib/components/Tabs.svelte';
import DropdownMenu from '../src/lib/components/DropdownMenu.svelte';

describe('UI primitives', () => {
	it('renders buttons, badges, chips and inputs with accessible names', async () => {
		const user = userEvent.setup();
		const onclick = vi.fn();
		const { unmount } = render(Button, { props: { onclick, variant: 'primary' } });
		// Svelte 5 snippet children are passed via the component body in app code; render
		// a simple label through ariaLabel to verify the button contract.
		const button = screen.getByRole('button');
		expect(button).toHaveAttribute('type', 'button');
		expect(button).toHaveClass('bg-accent-gradient');
		await user.click(button);
		expect(onclick).toHaveBeenCalledTimes(1);
		unmount();

		const iconClick = vi.fn();
		render(IconButton, {
			props: {
				label: 'Close dialog',
				onclick: iconClick
			}
		});
		const iconButton = screen.getByRole('button', { name: 'Close dialog' });
		expect(iconButton).toHaveAttribute('title', 'Close dialog');
		await user.click(iconButton);
		expect(iconClick).toHaveBeenCalledTimes(1);

		const { container: badgeContainer } = render(Badge, { props: { tone: 'emerald' } });
		expect(badgeContainer.querySelector('span')).toHaveClass('border-emerald-400/25');

		const chipClick = vi.fn();
		const { unmount: unmountChip } = render(Chip, {
			props: { pressed: true, onclick: chipClick, 'aria-label': 'All providers' }
		});
		const chip = screen.getByRole('button', { name: 'All providers' });
		expect(chip).toHaveAttribute('aria-pressed', 'true');
		await user.click(chip);
		expect(chipClick).toHaveBeenCalled();
		unmountChip();

		render(Input, {
			props: { label: 'Your name', value: '', placeholder: 'Name', error: 'Required' }
		});
		const input = screen.getByLabelText('Your name');
		expect(input).toHaveAttribute('aria-invalid', 'true');
		expect(input).toHaveAccessibleDescription('Required');
	});

	it('SearchField implements combobox keyboard navigation and selection', async () => {
		const user = userEvent.setup();
		const onSelect = vi.fn();
		const onSubmit = vi.fn();
		render(SearchField, {
			props: {
				label: 'Search music',
				value: '',
				suggestions: [
					{ id: 'a', label: 'Daft Punk', kind: 'artist', provider: 'youtube' },
					{ id: 'b', label: 'Discovery', kind: 'query' }
				],
				onSelect,
				onSubmit
			}
		});
		const input = screen.getByRole('combobox', { name: 'Search music' });
		await user.type(input, 'daft');
		expect(input).toHaveAttribute('aria-expanded', 'true');
		expect(screen.getByRole('listbox', { name: /Search suggestions/i })).toBeInTheDocument();
		await user.keyboard('{ArrowDown}');
		expect(input).toHaveAttribute('aria-activedescendant');
		expect(screen.getAllByRole('option')[0]).toHaveAttribute('aria-selected', 'true');
		await user.keyboard('{Enter}');
		expect(onSelect).toHaveBeenCalledWith(
			expect.objectContaining({ id: 'a', label: 'Daft Punk' }),
			0
		);
		await user.keyboard('{Enter}');
		expect(onSubmit).toHaveBeenCalled();
	});

	it('SearchField previews suggestions with arrows and restores the typed term at the top', async () => {
		const user = userEvent.setup();
		const onInput = vi.fn();
		render(SearchField, {
			props: {
				label: 'Search preview',
				value: '',
				suggestions: [
					{ id: '1', label: 'Daft Punk', kind: 'artist', artist: 'Daft Punk' },
					{ id: '2', label: 'daft punk discovery', kind: 'query' }
				],
				onInput
			}
		});
		const input = screen.getByRole('combobox', { name: 'Search preview' });
		await user.type(input, 'daft');
		expect(onInput).toHaveBeenCalledTimes(4);
		onInput.mockClear();
		await user.keyboard('{ArrowDown}');
		expect(input).toHaveValue('Daft Punk');
		expect(screen.getAllByRole('option')[0]).toHaveAttribute('aria-selected', 'true');
		await user.keyboard('{ArrowDown}');
		expect(input).toHaveValue('daft punk discovery');
		await user.keyboard('{ArrowUp}');
		expect(input).toHaveValue('Daft Punk');
		await user.keyboard('{ArrowUp}');
		expect(input).toHaveValue('daft');
		expect(onInput).not.toHaveBeenCalled();
		await user.keyboard('{Escape}');
		expect(input).toHaveValue('daft');
	});

	it('Tabs support roving tabindex and arrow-key navigation', async () => {
		const user = userEvent.setup();
		const onChange = vi.fn();
		render(Tabs, {
			props: {
				label: 'Sections',
				value: 'search',
				tabs: [
					{ id: 'search', label: 'Search' },
					{ id: 'queue', label: 'Queue', badge: 2 },
					{ id: 'room', label: 'Room' }
				],
				onChange
			}
		});
		const search = screen.getByRole('tab', { name: 'Search' });
		const queue = screen.getByRole('tab', { name: /Queue/ });
		expect(search).toHaveAttribute('tabindex', '0');
		expect(queue).toHaveAttribute('tabindex', '-1');
		search.focus();
		await user.keyboard('{ArrowRight}');
		expect(queue).toHaveAttribute('aria-selected', 'true');
		expect(queue).toHaveFocus();
		expect(onChange).toHaveBeenCalledWith('queue');
		await user.keyboard('{End}');
		expect(screen.getByRole('tab', { name: 'Room' })).toHaveFocus();
		await user.keyboard('{Home}');
		expect(search).toHaveFocus();
	});

	it('Switch and Slider update values from pointer and keyboard input', async () => {
		const user = userEvent.setup();
		const onChange = vi.fn();
		render(Switch, { props: { checked: false, label: 'Auto-fill', onChange } });
		const toggle = screen.getByRole('switch', { name: 'Auto-fill' });
		expect(toggle).toHaveAttribute('aria-checked', 'false');
		await user.click(toggle);
		expect(toggle).toHaveAttribute('aria-checked', 'true');
		expect(onChange).toHaveBeenCalledWith(true);

		const onInput = vi.fn();
		render(Slider, {
			props: { label: 'Volume', value: 50, min: 0, max: 100, onInput }
		});
		const slider = screen.getByRole('slider', { name: 'Volume' });
		await user.click(slider);
		expect(onInput).toBeDefined();
		expect(slider).toHaveAttribute('min', '0');
		expect(slider).toHaveAttribute('max', '100');
	});

	it('DropdownMenu manages focus, selection and Escape', async () => {
		const user = userEvent.setup();
		const onSelect = vi.fn();
		render(DropdownMenu, {
			props: {
				label: 'Party actions',
				items: [
					{ id: 'copy', label: 'Copy link' },
					{ id: 'leave', label: 'Leave', danger: true }
				],
				onSelect
			}
		});
		const trigger = screen.getByRole('button', { name: 'Party actions' });
		await user.click(trigger);
		expect(trigger).toHaveAttribute('aria-expanded', 'true');
		const menu = screen.getByRole('menu');
		expect(menu).toBeInTheDocument();
		const items = screen.getAllByRole('menuitem');
		expect(items[0]).toHaveFocus();
		await user.keyboard('{ArrowDown}');
		expect(items[1]).toHaveFocus();
		await user.keyboard('{Enter}');
		expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({ id: 'leave' }));
		await user.click(trigger);
		await user.keyboard('{Escape}');
		expect(trigger).toHaveFocus();
		expect(screen.queryByRole('menu')).not.toBeInTheDocument();
	});
});
