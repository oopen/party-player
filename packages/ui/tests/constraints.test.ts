import { describe, expect, it } from 'vitest';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import path from 'node:path';

const root = path.resolve(import.meta.dirname, '..');
const srcRoot = path.join(root, 'src');

function walk(dir: string, out: string[] = []): string[] {
	for (const entry of readdirSync(dir)) {
		const full = path.join(dir, entry);
		if (statSync(full).isDirectory()) walk(full, out);
		else out.push(full);
	}
	return out;
}

const sourceFiles = walk(srcRoot);
const svelteFiles = sourceFiles.filter((file) => file.endsWith('.svelte'));
const allSource = sourceFiles.map((file) => readFileSync(file, 'utf8')).join('\n');

describe('strict CSP and performance constraints', () => {
	it('contains no inline style attributes, @html rendering or Tauri imports', () => {
		for (const file of svelteFiles) {
			const text = readFileSync(file, 'utf8');
			expect(text, `${file} must not use style= attributes`).not.toMatch(/\sstyle\s*=/);
			expect(text, `${file} must not use {@html}`).not.toContain('{@html');
		}
		expect(allSource).not.toMatch(/@tauri-apps|from ['"]tauri['"]/);
		expect(allSource).not.toContain('unsafe-inline');
		expect(allSource).not.toContain('unsafe-eval');
	});

	it('keeps dark tokens, safe areas, reduced motion and no backdrop-filter', () => {
		const baseCss = readFileSync(path.join(srcRoot, 'styles/base.css'), 'utf8');
		const tokensCss = readFileSync(path.join(srcRoot, 'styles/tokens.css'), 'utf8');
		const allCss = `${baseCss}\n${tokensCss}`;
		expect(allCss).not.toMatch(/backdrop-filter|filter:\s*blur/i);
		expect(baseCss).toContain('prefers-reduced-motion: reduce');
		expect(tokensCss).toContain('--pp-touch-target: 44px');
		expect(tokensCss).toContain('--pp-safe-bottom');
		expect(tokensCss).toContain('color-scheme: dark');
		const readme = readFileSync(path.join(root, 'README.md'), 'utf8');
		expect(readme).toContain('bits-ui');
		expect(readme).toContain('2.24.4');
	});
});
