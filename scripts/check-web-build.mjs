#!/usr/bin/env node
// Validate built Master, Guest and TV frontend outputs for strict CSP, asset graph, PWA
// artifacts, source maps and gzip budgets.
//
// Usage:
//   node scripts/check-web-build.mjs [--guest-only | --master-only]
//     [--guest-dir <dir>] [--master-dir <dir>] [--budgets <json-file>]
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { gzipSync } from 'node:zlib';

const root = path.resolve(import.meta.dirname, '..');

export const DEFAULT_BUDGETS = {
	guest: {
		htmlGzipBytes: 80 * 1024,
		jsGzipBytes: 500 * 1024,
		cssGzipBytes: 120 * 1024
	},
	master: {
		htmlGzipBytes: 80 * 1024,
		jsGzipBytes: 1200 * 1024,
		cssGzipBytes: 300 * 1024
	}
};

const TEXT_ASSET_ATTRIBUTES = new Map([
	['script', ['src']],
	['link', ['href', 'imagesrcset']],
	['img', ['src', 'srcset']],
	['source', ['src', 'srcset']],
	['video', ['src', 'poster']],
	['audio', ['src']],
	['iframe', ['src']],
	['object', ['data']],
	['embed', ['src']]
]);

const LINK_ASSET_RELS = new Set([
	'stylesheet',
	'icon',
	'shortcut icon',
	'apple-touch-icon',
	'manifest',
	'modulepreload',
	'preload'
]);

function sha256Hex(input) {
	return createHash('sha256').update(input).digest('hex');
}

function toPosix(value) {
	return value.replaceAll('\\', '/');
}

function walkFiles(dir, out = []) {
	if (!fs.existsSync(dir)) return out;
	for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
		const full = path.join(dir, entry.name);
		if (entry.isDirectory()) walkFiles(full, out);
		else if (entry.isFile()) out.push(full);
	}
	return out;
}

function rel(rootDir, file) {
	return toPosix(path.relative(rootDir, file));
}

function gzipBytes(buffer) {
	return gzipSync(buffer, { level: 9 }).length;
}

function isExternalUrl(value) {
	const trimmed = value.trim();
	return /^(?:[a-z][a-z0-9+.-]*:)?\/\//i.test(trimmed) || /^https?:/i.test(trimmed);
}

function isIgnoredUrl(value) {
	const trimmed = value.trim();
	return (
		!trimmed ||
		trimmed.startsWith('#') ||
		trimmed.startsWith('data:') ||
		trimmed.startsWith('blob:') ||
		trimmed.startsWith('mailto:') ||
		trimmed.startsWith('tel:') ||
		trimmed.startsWith('javascript:')
	);
}

function parseAttributes(tagText) {
	const attributes = new Map();
	const attrPattern = /([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g;
	let match;
	while ((match = attrPattern.exec(tagText)) !== null) {
		const name = match[1].toLowerCase();
		if (name === tagText.slice(0, match.index).trim().toLowerCase()) continue;
		const value = match[2] ?? match[3] ?? match[4] ?? '';
		attributes.set(name, value);
	}
	return attributes;
}

function resolveLocalReference(reference, htmlFile, buildDir) {
	const clean = reference.split('#')[0].split('?')[0];
	if (!clean) return null;
	if (clean.startsWith('/')) {
		const candidate = path.resolve(buildDir, `.${clean}`);
		return candidate.startsWith(buildDir) ? candidate : null;
	}
	if (clean.startsWith('./') || clean.startsWith('../')) {
		return path.resolve(path.dirname(htmlFile), clean);
	}
	// Vite SvelteKit sometimes emits relative paths without a leading ./.
	return path.resolve(path.dirname(htmlFile), clean);
}

function checkHtmlFile(file, buildDir, errors, options = {}) {
	const strictCsp = options.strictCsp !== false;
	const html = fs.readFileSync(file, 'utf8');
	const relative = rel(buildDir, file);
	const tagPattern = /<([a-zA-Z][a-zA-Z0-9:-]*)([^>]*)>/g;
	let tagMatch;
	const parsedTags = [];
	while ((tagMatch = tagPattern.exec(html)) !== null) {
		const tag = tagMatch[1].toLowerCase();
		const attrText = tagMatch[2];
		const attrs = parseAttributes(attrText);
		parsedTags.push({ tag, attrs, raw: tagMatch[0] });
		if (strictCsp && /\sstyle\s*=/i.test(attrText)) {
			errors.push(`${relative}: inline style= attribute is forbidden under strict CSP (${tag})`);
		}
		for (const attrName of attrs.keys()) {
			if (strictCsp && /^on[a-z]+$/.test(attrName)) {
				errors.push(`${relative}: inline event handler ${attrName}= is forbidden under strict CSP`);
			}
		}
		for (const [attrName, attrValue] of attrs) {
			if (/javascript\s*:/i.test(attrValue)) {
				errors.push(`${relative}: javascript: URL is forbidden (${tag} ${attrName})`);
			}
		}
		if (strictCsp && tag === 'style') {
			errors.push(`${relative}: inline <style> blocks are forbidden under strict CSP`);
		}
		if (strictCsp && tag === 'script') {
			const src = attrs.get('src');
			if (!src) {
				errors.push(`${relative}: inline <script> without external src is forbidden`);
			}
			const closeIndex = html.indexOf('</script', tagMatch.index + tagMatch[0].length);
			if (closeIndex >= 0) {
				const body = html.slice(tagMatch.index + tagMatch[0].length, closeIndex).trim();
				if (body.length > 0) {
					errors.push(`${relative}: inline <script> body is forbidden under strict CSP`);
				}
			}
		}
	}

	if (strictCsp && /<script\b/i.test(html) && parsedTags.filter((entry) => entry.tag === 'script').length === 0) {
		errors.push(`${relative}: malformed script tag`);
	}
	if (strictCsp && /\sstyle\s*=/i.test(html) && !parsedTags.some((entry) => /\sstyle\s*=/i.test(entry.raw))) {
		errors.push(`${relative}: inline style attribute is forbidden`);
	}

	for (const { tag, attrs } of parsedTags) {
		if (tag === 'link' && attrs.has('rel')) {
			const rels = attrs.get('rel').toLowerCase().split(/\s+/).filter(Boolean);
			const isAssetLink = rels.some((value) => LINK_ASSET_RELS.has(value));
			if (!isAssetLink) continue;
		}
		const attrNames = TEXT_ASSET_ATTRIBUTES.get(tag);
		if (!attrNames) continue;
		for (const attrName of attrNames) {
			const value = attrs.get(attrName);
			if (!value) continue;
			const refs = attrName === 'srcset' || attrName === 'imagesrcset'
				? value.split(',').map((part) => part.trim().split(/\s+/)[0]).filter(Boolean)
				: [value.trim()];
			for (const ref of refs) {
				if (isIgnoredUrl(ref)) continue;
				if (isExternalUrl(ref)) {
					errors.push(`${relative}: external asset URL is forbidden (${tag} ${attrName}="${ref}")`);
					continue;
				}
				if (ref.startsWith('data:')) continue;
				const resolved = resolveLocalReference(ref, file, buildDir);
				if (!resolved || !resolved.startsWith(buildDir)) {
					errors.push(`${relative}: asset path escapes the build directory (${ref})`);
					continue;
				}
				if (!fs.existsSync(resolved) || !fs.statSync(resolved).isFile()) {
					errors.push(`${relative}: referenced asset is missing: ${ref}`);
				}
			}
		}
	}
}

function checkCssFile(file, buildDir, errors) {
	const css = fs.readFileSync(file, 'utf8');
	const relative = rel(buildDir, file);
	if (/sourceMappingURL=/i.test(css)) {
		errors.push(`${relative}: source map reference is forbidden in release output`);
	}
	const urlPattern = /url\(\s*(?:"([^"]*)"|'([^']*)'|([^)'"\s]+))\s*\)/g;
	let match;
	while ((match = urlPattern.exec(css)) !== null) {
		const ref = (match[1] ?? match[2] ?? match[3] ?? '').trim();
		if (isIgnoredUrl(ref)) continue;
		if (isExternalUrl(ref)) {
			errors.push(`${relative}: external CSS URL is forbidden (${ref})`);
			continue;
		}
		const clean = ref.split('#')[0].split('?')[0];
		if (!clean) continue;
		const resolved = clean.startsWith('/')
			? path.resolve(buildDir, `.${clean}`)
			: path.resolve(path.dirname(file), clean);
		if (!resolved.startsWith(buildDir) || !fs.existsSync(resolved)) {
			errors.push(`${relative}: CSS asset is missing or escapes build dir: ${ref}`);
		}
	}
	const importPattern = /@import\s+(?:url\()?\s*["']([^"']+)["']/g;
	while ((match = importPattern.exec(css)) !== null) {
		const ref = match[1];
		if (isExternalUrl(ref)) errors.push(`${relative}: external @import is forbidden (${ref})`);
	}
	if (/backdrop-filter\s*:/i.test(css)) {
		errors.push(`${relative}: backdrop-filter is forbidden in Guest/TV CSS`);
	}
}

function checkSourceMaps(files, buildDir, errors) {
	for (const file of files) {
		const relative = rel(buildDir, file);
		if (relative.endsWith('.map')) {
			errors.push(`${relative}: source maps are forbidden in release output`);
		}
		if (relative.endsWith('.js') && /sourceMappingURL=/i.test(fs.readFileSync(file, 'utf8'))) {
			errors.push(`${relative}: source map reference is forbidden in release output`);
		}
	}
}

function checkPngDimensions(file, expectedSizes, label, errors) {
	const bytes = fs.readFileSync(file);
	const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
	if (bytes.length < 24 || !bytes.subarray(0, 8).equals(signature)) {
		errors.push(`${label}: not a valid PNG file`);
		return;
	}
	const width = bytes.readUInt32BE(16);
	const height = bytes.readUInt32BE(20);
	if (width !== height) errors.push(`${label}: icon must be square (${width}x${height})`);
	for (const size of expectedSizes) {
		const numeric = Number.parseInt(size, 10);
		if (Number.isFinite(numeric) && numeric > 0 && numeric !== width) {
			errors.push(`${label}: declared size ${size} does not match PNG ${width}x${height}`);
		}
	}
}

function checkManifest(file, buildDir, errors, requireFullscreen) {
	const relative = rel(buildDir, file);
	let manifest;
	try {
		manifest = JSON.parse(fs.readFileSync(file, 'utf8'));
	} catch (error) {
		errors.push(`${relative}: invalid JSON (${error instanceof Error ? error.message : String(error)})`);
		return null;
	}
	if (manifest.disabled === true) {
		errors.push(`${relative}: manifest must not be disabled`);
	}
	for (const field of ['name', 'short_name', 'start_url', 'display', 'background_color', 'theme_color']) {
		if (typeof manifest[field] !== 'string' || !manifest[field].trim()) {
			errors.push(`${relative}: missing ${field}`);
		}
	}
	if (requireFullscreen && !['fullscreen', 'standalone'].includes(manifest.display)) {
		errors.push(`${relative}: TV display should be fullscreen or standalone`);
	}
	if (typeof manifest.start_url === 'string' && isExternalUrl(manifest.start_url)) {
		errors.push(`${relative}: start_url must be local`);
	}
	if (!Array.isArray(manifest.icons) || manifest.icons.length === 0) {
		errors.push(`${relative}: icons array is required`);
		return manifest;
	}
	const seenSizes = new Set();
	let hasMaskable = false;
	for (const icon of manifest.icons) {
		if (!icon || typeof icon.src !== 'string') {
			errors.push(`${relative}: icon entry is missing src`);
			continue;
		}
		if (isExternalUrl(icon.src) || icon.src.startsWith('//')) {
			errors.push(`${relative}: external icon URL is forbidden (${icon.src})`);
			continue;
		}
		const iconPath = path.resolve(path.dirname(file), icon.src.split('#')[0].split('?')[0]);
		if (!iconPath.startsWith(buildDir) || !fs.existsSync(iconPath)) {
			errors.push(`${relative}: manifest icon is missing: ${icon.src}`);
			continue;
		}
		if (typeof icon.sizes === 'string') {
			const sizes = icon.sizes
				.split(/\s+/)
				.filter((size) => /^\d+x\d+$/.test(size));
			for (const size of sizes) seenSizes.add(size);
			if (icon.path?.endsWith('.png') || icon.src.endsWith('.png')) {
				checkPngDimensions(iconPath, sizes, `${relative} (${icon.src})`, errors);
			}
		}
		if (typeof icon.purpose === 'string' && icon.purpose.split(/\s+/).includes('maskable')) {
			hasMaskable = true;
		}
	}
	if (!seenSizes.has('192x192') || !seenSizes.has('512x512')) {
		errors.push(`${relative}: icons must include 192x192 and 512x512 sizes`);
	}
	if (!hasMaskable) {
		errors.push(`${relative}: a maskable icon entry is required`);
	}
	return manifest;
}

function checkGuestManifestFile(file, buildDir, errors) {
	const relative = rel(buildDir, file);
	if (!fs.existsSync(file)) {
		errors.push(`${relative}: missing guest asset manifest (run just build-guest)`);
		return null;
	}
	let manifest;
	try {
		manifest = JSON.parse(fs.readFileSync(file, 'utf8'));
	} catch (error) {
		errors.push(`${relative}: invalid JSON (${error instanceof Error ? error.message : String(error)})`);
		return null;
	}
	if (typeof manifest.buildId !== 'string' || !/^[0-9a-f]{16,64}$/.test(manifest.buildId)) {
		errors.push(`${relative}: buildId must be a deterministic hex hash`);
	}
	if (typeof manifest.version !== 'string' || !manifest.version.trim()) {
		errors.push(`${relative}: version is required`);
	}
	if (!manifest.entries || manifest.entries.guest !== 'index.html' || manifest.entries.screen !== 'screen.html') {
		errors.push(`${relative}: entries.guest and entries.screen must map to index.html and screen.html`);
	}
	if (!Array.isArray(manifest.files) || manifest.files.length === 0) {
		errors.push(`${relative}: files array is required`);
		return manifest;
	}
	const paths = new Set();
	const immutablePaths = new Set();
	for (const entry of manifest.files) {
		if (!entry || typeof entry.path !== 'string' || !entry.path) {
			errors.push(`${relative}: file entry is missing path`);
			continue;
		}
		if (
			entry.path.startsWith('/') ||
			entry.path.includes('\\') ||
			entry.path.split('/').includes('..')
		) {
			errors.push(`${relative}: unsafe asset path ${entry.path}`);
			continue;
		}
		if (paths.has(entry.path)) {
			errors.push(`${relative}: duplicate asset path ${entry.path}`);
			continue;
		}
		paths.add(entry.path);
		const full = path.resolve(buildDir, entry.path);
		if (!full.startsWith(buildDir) || !fs.existsSync(full)) {
			errors.push(`${relative}: listed asset is missing on disk: ${entry.path}`);
			continue;
		}
		const bytes = fs.readFileSync(full);
		if (typeof entry.bytes !== 'number' || entry.bytes !== bytes.length) {
			errors.push(`${relative}: byte size mismatch for ${entry.path}`);
		}
		if (typeof entry.hash !== 'string' || entry.hash !== sha256Hex(bytes)) {
			errors.push(`${relative}: hash mismatch for ${entry.path}`);
		}
		if (typeof entry.contentType !== 'string' || !entry.contentType) {
			errors.push(`${relative}: contentType missing for ${entry.path}`);
		}
		if (typeof entry.immutable !== 'boolean') {
			errors.push(`${relative}: immutable flag missing for ${entry.path}`);
		}
		if (entry.immutable) {
			if (!entry.path.startsWith('assets/')) {
				errors.push(`${relative}: only assets/* may be immutable (${entry.path})`);
			}
			immutablePaths.add(entry.path);
		}
	}
	for (const required of [
		'index.html',
		'screen.html',
		'manifest.webmanifest',
		'screen.webmanifest',
		'sw.js',
		'icons/icon-192.png',
		'icons/icon-512.png',
		'icons/icon-maskable-512.png'
	]) {
		if (!paths.has(required)) errors.push(`${relative}: missing required asset ${required}`);
	}
	return { manifest, paths, immutablePaths };
}

function checkServiceWorker(file, buildDir, manifestInfo, errors) {
	const relative = rel(buildDir, file);
	if (!fs.existsSync(file)) {
		errors.push(`${relative}: missing generated service worker`);
		return;
	}
	const script = fs.readFileSync(file, 'utf8');
	if (/sourceMappingURL=/i.test(script)) {
		errors.push(`${relative}: source map reference is forbidden`);
	}
	const buildId = manifestInfo?.manifest?.buildId;
	if (buildId) {
		if (!script.includes(`const BUILD_ID = '${buildId}'`)) {
			errors.push(`${relative}: BUILD_ID does not match asset-manifest buildId ${buildId}`);
		}
		if (!script.includes(`party-player-guest-${buildId}`)) {
			errors.push(`${relative}: cache VERSION does not match buildId`);
		}
	}
	if (!script.includes('SKIP_WAITING')) {
		errors.push(`${relative}: SKIP_WAITING message contract is missing`);
	}
	if (!script.includes('self.skipWaiting()')) {
		errors.push(`${relative}: skipWaiting() handling is missing`);
	}
	const listMatch = /const PRECACHE = (\[[\s\S]*?\]);/.exec(script);
	if (!listMatch) {
		errors.push(`${relative}: PRECACHE list is missing`);
		return;
	}
	let precache;
	try {
		precache = JSON.parse(listMatch[1]);
	} catch (error) {
		errors.push(`${relative}: PRECACHE is not valid JSON (${error instanceof Error ? error.message : String(error)})`);
		return;
	}
	if (!Array.isArray(precache)) {
		errors.push(`${relative}: PRECACHE must be an array`);
		return;
	}
	const precacheSet = new Set(precache);
	for (const route of ['/', '/join', '/screen']) {
		if (!precacheSet.has(route)) errors.push(`${relative}: precache missing route ${route}`);
	}
	for (const assetPath of manifestInfo?.immutablePaths ?? []) {
		if (!precacheSet.has(`/${assetPath}`)) {
			errors.push(`${relative}: precache missing immutable asset /${assetPath}`);
		}
	}
	for (const entry of precache) {
		if (typeof entry !== 'string' || !entry.startsWith('/')) {
			errors.push(`${relative}: invalid precache entry ${JSON.stringify(entry)}`);
			continue;
		}
		if (entry.startsWith('/api') || entry.startsWith('/ws')) {
			errors.push(`${relative}: service worker must never precache API/WS endpoints (${entry})`);
		}
		if (entry === '/sw.js' || entry.endsWith('.html')) {
			errors.push(`${relative}: precache should use served routes/assets, not ${entry}`);
		}
		if (entry.startsWith('/assets/') || entry.startsWith('/icons/') || entry.endsWith('.webmanifest')) {
			const diskPath = path.join(buildDir, entry.slice(1));
			if (!fs.existsSync(diskPath)) {
				errors.push(`${relative}: precache entry does not exist on disk: ${entry}`);
			}
		}
	}
	if (!script.includes("url.pathname.startsWith('/api/')")) {
		errors.push(`${relative}: fetch handler must exclude /api/*`);
	}
	if (!script.includes("url.pathname === '/ws'")) {
		errors.push(`${relative}: fetch handler must exclude /ws`);
	}
	if (!script.includes('/api/thumbnail/')) {
		errors.push(`${relative}: bounded thumbnail runtime cache branch is missing`);
	}
}

function mergeBudgetOverrides(base, overrides) {
	const result = {
		guest: { ...base.guest },
		master: { ...base.master }
	};
	if (!overrides || typeof overrides !== 'object') return result;
	for (const target of ['guest', 'master']) {
		const source = overrides[target];
		if (!source || typeof source !== 'object') continue;
		for (const [key, value] of Object.entries(source)) {
			if (!(key in result[target])) continue;
			if (typeof value !== 'number' || !Number.isFinite(value) || value <= 0) {
				throw new Error(`Invalid budget override ${target}.${key}: expected a positive number`);
			}
			result[target][key] = Math.floor(value);
		}
	}
	return result;
}

function enforceBudgets(target, stats, budgets, errors) {
	const gzipSummary = `html=${(stats.htmlGzip / 1024).toFixed(1)} KiB, js=${(stats.jsGzip / 1024).toFixed(1)} KiB, css=${(stats.cssGzip / 1024).toFixed(1)} KiB`;
	if (stats.htmlGzip > budgets.htmlGzipBytes) {
		errors.push(
			`${target}: HTML gzip budget exceeded (${gzipSummary}; max HTML ${(budgets.htmlGzipBytes / 1024).toFixed(0)} KiB)`
		);
	}
	if (stats.jsGzip > budgets.jsGzipBytes) {
		errors.push(
			`${target}: JS gzip budget exceeded (${gzipSummary}; max JS ${(budgets.jsGzipBytes / 1024).toFixed(0)} KiB)`
		);
	}
	if (stats.cssGzip > budgets.cssGzipBytes) {
		errors.push(
			`${target}: CSS gzip budget exceeded (${gzipSummary}; max CSS ${(budgets.cssGzipBytes / 1024).toFixed(0)} KiB)`
		);
	}
	return gzipSummary;
}

export function validateGuestBuild(guestDir, budgets = DEFAULT_BUDGETS.guest) {
	const errors = [];
	const dir = path.resolve(guestDir);
	if (!fs.existsSync(dir) || !fs.statSync(dir).isDirectory()) {
		return {
			errors: [`guest: build directory is missing: ${dir} (run just build-guest)`],
			summary: null
		};
	}
	const files = walkFiles(dir);
	if (files.length === 0) {
		return { errors: [`guest: build directory is empty: ${dir} (run just build-guest)`], summary: null };
	}
	const htmlFiles = files.filter((file) => file.endsWith('.html'));
	if (!htmlFiles.some((file) => rel(dir, file) === 'index.html')) {
		errors.push('guest: missing index.html shell');
	}
	if (!htmlFiles.some((file) => rel(dir, file) === 'screen.html')) {
		errors.push('guest: missing screen.html shell');
	}
	for (const file of htmlFiles) checkHtmlFile(file, dir, errors);
	for (const file of files.filter((entry) => entry.endsWith('.css'))) {
		checkCssFile(file, dir, errors);
	}
	for (const file of files.filter((entry) => entry.endsWith('.js'))) {
		const relative = rel(dir, file);
		if (relative === 'sw.js') continue;
		const js = fs.readFileSync(file, 'utf8');
		if (/sourceMappingURL=/i.test(js)) {
			errors.push(`${relative}: source map reference is forbidden in release output`);
		}
		if (/backdrop-filter\s*:/i.test(js)) {
			errors.push(`${relative}: backdrop-filter is forbidden in Guest/TV JS-injected CSS`);
		}
	}
	for (const file of htmlFiles) {
		const html = fs.readFileSync(file, 'utf8');
		const relative = rel(dir, file);
		if (/docs\.googleapis\.com|fonts\.gstatic\.com|cdn\.jsdelivr\.net|unpkg\.com/i.test(html)) {
			errors.push(`${relative}: external CDN/font reference is forbidden`);
		}
	}
	checkSourceMaps(files, dir, errors);
	const manifestInfo = checkGuestManifestFile(path.join(dir, 'asset-manifest.json'), dir, errors);
	checkServiceWorker(path.join(dir, 'sw.js'), dir, manifestInfo, errors);
	checkManifest(path.join(dir, 'manifest.webmanifest'), dir, errors, false);
	checkManifest(path.join(dir, 'screen.webmanifest'), dir, errors, true);

	const stats = {
		htmlGzip: 0,
		jsGzip: 0,
		cssGzip: 0
	};
	for (const file of files) {
		const relative = rel(dir, file);
		const bytes = fs.readFileSync(file);
		if (relative.endsWith('.html')) stats.htmlGzip += gzipBytes(bytes);
		else if (relative.endsWith('.js')) stats.jsGzip += gzipBytes(bytes);
		else if (relative.endsWith('.css')) stats.cssGzip += gzipBytes(bytes);
	}
	const summary = enforceBudgets('guest', stats, budgets, errors);
	return { errors, summary, stats, manifestInfo };
}

export function validateMasterBuild(masterDir, budgets = DEFAULT_BUDGETS.master) {
	const errors = [];
	const dir = path.resolve(masterDir);
	if (!fs.existsSync(dir) || !fs.statSync(dir).isDirectory()) {
		return {
			errors: [`master: build directory is missing: ${dir} (run just build-master)`],
			summary: null
		};
	}
	const files = walkFiles(dir);
	if (!fs.existsSync(path.join(dir, 'index.html'))) {
		errors.push('master: missing index.html');
	}
	for (const file of files.filter((entry) => entry.endsWith('.html'))) {
		// Master is a Tauri SvelteKit SPA whose static fallback contains SvelteKit's
		// hashed-boot module loader; strict no-inline CSP applies to Guest/TV shells.
		checkHtmlFile(file, dir, errors, { strictCsp: false });
	}
	for (const file of files.filter((entry) => entry.endsWith('.css'))) {
		checkCssFile(file, dir, errors);
	}
	checkSourceMaps(files, dir, errors);
	const stats = { htmlGzip: 0, jsGzip: 0, cssGzip: 0 };
	for (const file of files) {
		const relative = rel(dir, file);
		const bytes = fs.readFileSync(file);
		if (relative.endsWith('.html')) stats.htmlGzip += gzipBytes(bytes);
		else if (relative.endsWith('.js')) stats.jsGzip += gzipBytes(bytes);
		else if (relative.endsWith('.css')) stats.cssGzip += gzipBytes(bytes);
	}
	const summary = enforceBudgets('master', stats, budgets, errors);
	return { errors, summary, stats };
}

export function validateAllBuilds(options = {}) {
	const repoRoot = options.repoRoot ?? root;
	const budgets = mergeBudgetOverrides(DEFAULT_BUDGETS, options.budgetOverrides);
	const errors = [];
	const summaries = [];
	if (!options.guestOnly) {
		const master = validateMasterBuild(
			options.masterDir ?? path.join(repoRoot, 'apps/master/build'),
			budgets.master
		);
		errors.push(...master.errors);
		if (master.summary) summaries.push(`master: ${master.summary}`);
	}
	if (!options.masterOnly) {
		const guest = validateGuestBuild(
			options.guestDir ?? path.join(repoRoot, 'build/guest'),
			budgets.guest
		);
		errors.push(...guest.errors);
		if (guest.summary) summaries.push(`guest: ${guest.summary}`);
	}
	return { errors, summaries };
}

function parseCliArgs(argv) {
	const options = {
		guestOnly: false,
		masterOnly: false,
		budgetFile: null,
		masterDir: null,
		guestDir: null
	};
	for (let index = 0; index < argv.length; index += 1) {
		const arg = argv[index];
		if (arg === '--guest-only') options.guestOnly = true;
		else if (arg === '--master-only') options.masterOnly = true;
		else if (arg === '--budgets') options.budgetFile = path.resolve(argv[++index] ?? '');
		else if (arg === '--master-dir') options.masterDir = path.resolve(argv[++index] ?? '');
		else if (arg === '--guest-dir') options.guestDir = path.resolve(argv[++index] ?? '');
		else if (arg === '-h' || arg === '--help') {
			console.log(
				'Usage: node scripts/check-web-build.mjs [--guest-only | --master-only] [--budgets <json>] [--guest-dir <dir>] [--master-dir <dir>]'
			);
			process.exit(0);
		} else {
			console.error(`Unknown argument: ${arg}`);
			process.exit(2);
		}
	}
	if (options.guestOnly && options.masterOnly) {
		console.error('--guest-only and --master-only are mutually exclusive');
		process.exit(2);
	}
	return options;
}

export function main(argv = process.argv.slice(2)) {
	const options = parseCliArgs(argv);
	let budgetOverrides = null;
	const budgetPath = options.budgetFile ?? process.env.PARTY_WEB_BUDGETS ?? null;
	if (budgetPath) {
		try {
			budgetOverrides = JSON.parse(fs.readFileSync(path.resolve(budgetPath), 'utf8'));
		} catch (error) {
			console.error(
				`Failed to read budget overrides from ${budgetPath}: ${error instanceof Error ? error.message : String(error)}`
			);
			process.exit(1);
		}
	}
	let result;
	try {
		result = validateAllBuilds({
			guestOnly: options.guestOnly,
			masterOnly: options.masterOnly,
			masterDir: options.masterDir ?? undefined,
			guestDir: options.guestDir ?? undefined,
			budgetOverrides
		});
	} catch (error) {
		console.error(error instanceof Error ? error.message : String(error));
		process.exit(1);
	}
	for (const summary of result.summaries) console.log(`Web build sizes (${summary})`);
	if (result.errors.length > 0) {
		for (const error of result.errors) console.error(`✗ ${error}`);
		console.error(`\nWeb build validation failed with ${result.errors.length} error(s).`);
		process.exit(1);
	}
	console.log('Web build validation passed.');
}

if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(import.meta.filename)) {
	main();
}
