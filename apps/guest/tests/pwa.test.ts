import { describe, expect, it } from 'vitest';
import {
	buildPrecacheList,
	computeBuildId,
	contentTypeFor,
	generateServiceWorkerScript,
	sha256Hex
} from '../vite-plugins/pwa';

describe('guest PWA build helpers', () => {
	it('computes deterministic build ids independent of input order', () => {
		const files = [
			{ path: 'assets/app-a.js', hash: sha256Hex('a') },
			{ path: 'index.html', hash: sha256Hex('index') }
		];
		const reversed = [...files].reverse();
		expect(computeBuildId(files)).toBe(computeBuildId(reversed));
		expect(computeBuildId(files)).toMatch(/^[0-9a-f]{32}$/);
		expect(computeBuildId(files)).not.toBe(
			computeBuildId([{ path: 'index.html', hash: sha256Hex('other') }])
		);
	});

	it('builds precache list from immutable assets, icons, manifests and routes only', () => {
		const precache = buildPrecacheList([
			{ path: 'assets/guest-abc.js' },
			{ path: 'assets/guest-abc.css' },
			{ path: 'icons/icon-192.png' },
			{ path: 'manifest.webmanifest' },
			{ path: 'screen.webmanifest' },
			{ path: 'index.html' },
			{ path: 'screen.html' },
			{ path: 'sw.js' }
		]);
		expect(precache).toEqual([
			'/',
			'/assets/guest-abc.css',
			'/assets/guest-abc.js',
			'/icons/icon-192.png',
			'/join',
			'/manifest.webmanifest',
			'/screen',
			'/screen.webmanifest'
		]);
		expect(precache.some((entry) => entry.endsWith('.html') || entry === '/sw.js')).toBe(false);
	});

	it('generates a versioned service worker that skips api/ws and supports SKIP_WAITING', () => {
		const script = generateServiceWorkerScript({
			buildId: 'abc123',
			version: '0.1.2',
			precache: ['/', '/screen', '/assets/guest-abc.js']
		});
		expect(script).toContain("const BUILD_ID = 'abc123'");
		expect(script).toContain("const VERSION = 'party-player-guest-abc123'");
		expect(script).toContain("const SKIP_WAITING_MESSAGE = 'SKIP_WAITING'");
		expect(script).toContain("self.addEventListener('install'");
		expect(script).toContain("self.addEventListener('activate'");
		expect(script).toContain("self.addEventListener('fetch'");
		expect(script).toContain("url.pathname === '/ws'");
		expect(script).toContain("url.pathname.startsWith('/api/')");
		expect(script).toContain("url.pathname.startsWith('/api/thumbnail/')");
		expect(script).toContain('THUMBNAIL_MAX_ENTRIES = 64');
		expect(script).toContain('THUMBNAIL_MAX_BYTES = 12 * 1024 * 1024');
		expect(script).toContain('self.skipWaiting()');
		expect(script).toContain('/assets/guest-abc.js');
		expect(script).not.toContain('importScripts');
		expect(contentTypeFor('manifest.webmanifest')).toBe('application/manifest+json');
		expect(contentTypeFor('assets/app.js')).toBe('text/javascript; charset=utf-8');
	});
});
