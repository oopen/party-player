import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/svelte';
import axe from 'axe-core';
import AxeFixture from './AxeFixture.svelte';

describe('accessibility audit', () => {
	it('has no axe-core violations on a representative surface', async () => {
		const { container } = render(AxeFixture);
		const results = await axe.run(container, {
			rules: {
				'color-contrast': { enabled: false }
			}
		});
		expect(results.violations).toEqual([]);
	});
});
