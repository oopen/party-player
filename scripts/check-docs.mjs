#!/usr/bin/env node
// Validate repository documentation for broken relative links, leaked local paths,
// private signing-key references, and committed secrets.
//
// Usage:
//   node scripts/check-docs.mjs [--wiki-dir <dir>]
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(import.meta.dirname, '..');
const args = process.argv.slice(2);
let wikiDir = null;
for (let i = 0; i < args.length; i += 1) {
	if (args[i] === '--wiki-dir') {
		wikiDir = path.resolve(args[++i] ?? '');
	} else if (args[i] === '-h' || args[i] === '--help') {
		console.log('Usage: node scripts/check-docs.mjs [--wiki-dir <dir>]');
		process.exit(0);
	} else {
		console.error(`Unknown argument: ${args[i]}`);
		process.exit(2);
	}
}

const forbidden = [
	{
		label: 'local source path',
		pattern: new RegExp(`(?:${['~', 'src/'].join('/')}|/${'home'}/)`),
	},
	{
		label: 'private signing-key repository reference',
		pattern: new RegExp(
			`(?:${['oOpen', 'apps', 'keys'].join('-')}|${['my', 'app', 'keys'].join('-')})`,
			'i',
		),
	},
	{
		label: 'private key material',
		pattern: /-----BEGIN (?:OPENSSH |RSA |EC |DSA )?PRIVATE KEY-----/,
	},
	{
		label: 'hardcoded signing password',
		pattern:
			/(?:TAURI_SIGNING_PRIVATE_KEY_PASSWORD|ANDROID_KEYSTORE_PASSWORD|ANDROID_KEY_PASSWORD)\s*[:=]\s*(?!-|<|\$|$|\.\.\.|your|change|example|android\b)[^\s`'"]+/,
	},
];

const binaryExtensions = new Set([
	'.a',
	'.apk',
	'.bin',
	'.dll',
	'.dylib',
	'.exe',
	'.gif',
	'.gz',
	'.icns',
	'.ico',
	'.jpeg',
	'.jpg',
	'.keystore',
	'.m4a',
	'.mp3',
	'.onnx',
	'.opus',
	'.otf',
	'.pdf',
	'.p12',
	'.png',
	'.so',
	'.tar',
	'.ttf',
	'.wav',
	'.webm',
	'.webp',
	'.woff',
	'.woff2',
	'.xz',
	'.zip',
]);

function listRepoFiles() {
	const raw = execFileSync(
		'git',
		['ls-files', '-z', '--cached', '--others', '--exclude-standard'],
		{ cwd: root, encoding: 'utf8' },
	);
	return raw
		.split('\0')
		.filter(Boolean)
		.filter((file) => fs.existsSync(path.join(root, file)))
		.filter((file) => !file.startsWith('docs/website/'));
}

function isTextFile(file, fullPath) {
	const ext = path.extname(file).toLowerCase();
	if (binaryExtensions.has(ext)) return false;
	try {
		const stat = fs.statSync(fullPath);
		if (stat.size > 2_000_000) return false;
		const buffer = fs.readFileSync(fullPath);
		return !buffer.includes(0);
	} catch {
		return false;
	}
}

const errors = [];
const files = listRepoFiles();

for (const file of files) {
	const fullPath = path.join(root, file);
	if (!isTextFile(file, fullPath)) continue;
	const text = fs.readFileSync(fullPath, 'utf8');
	const lines = text.split(/\r?\n/);
	for (const { label, pattern } of forbidden) {
		const match = pattern.exec(text);
		if (!match) continue;
		const lineIndex = text.slice(0, match.index).split('\n').length - 1;
		errors.push(`${file}:${lineIndex + 1}: forbidden ${label}`);
	}
	lines.forEach((_line, index) => {
		// Avoid duplicate line reporting for the same file/pattern: first match is enough.
		void index;
	});
}

function slugifyHeading(text) {
	return text
		.toLowerCase()
		.replace(/`([^`]*)`/g, '$1')
		.replace(/<[^>]+>/g, '')
		.replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
		.replace(/[^\p{L}\p{N}\s-]/gu, '')
		.trim()
		.replace(/\s+/g, '-');
}

function headingAnchors(text) {
	const anchors = new Set();
	const lines = text.split(/\r?\n/);
	for (const line of lines) {
		const match = /^#{1,6}\s+(.+?)\s*#*\s*$/.exec(line);
		if (match) anchors.add(slugifyHeading(match[1]));
	}
	return anchors;
}

const markdownFiles = files.filter(
	(file) =>
		file.endsWith('.md') &&
		!file.startsWith('docs/website/') &&
		!file.startsWith('.specify/templates/') &&
		!file.startsWith('vendor/'),
);

for (const file of markdownFiles) {
	const fullPath = path.join(root, file);
	if (!isTextFile(file, fullPath)) continue;
	const text = fs.readFileSync(fullPath, 'utf8')
		.replace(/```[\s\S]*?```/g, (block) => block.replace(/[^\n]/g, ' '));
	const linkPattern = /!?\[[^\]]*\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g;
	for (const match of text.matchAll(linkPattern)) {
		let target = match[1].trim();
		if (
			!target ||
			target.startsWith('#') ||
			target.startsWith('http://') ||
			target.startsWith('https://') ||
			target.startsWith('mailto:') ||
			target.startsWith('data:')
		) {
			continue;
		}
		if (target.startsWith('<') && target.endsWith('>')) target = target.slice(1, -1);
		const [rawPath, anchor] = target.split('#');
		if (!rawPath) continue;
		let decoded = rawPath;
		try {
			decoded = decodeURIComponent(rawPath);
		} catch {
			// Keep the raw path for the error message.
		}
		const resolved = decoded.startsWith('/')
			? path.join(root, decoded.slice(1))
			: path.resolve(path.dirname(fullPath), decoded);
		const relativeToRoot = path.relative(root, resolved);
		const lineNumber = text.slice(0, match.index).split('\n').length;
		if (relativeToRoot.startsWith('..') || path.isAbsolute(relativeToRoot)) {
			errors.push(`${file}:${lineNumber}: link escapes repository: ${target}`);
			continue;
		}
		if (!fs.existsSync(resolved)) {
			errors.push(`${file}:${lineNumber}: broken relative link: ${target}`);
			continue;
		}
		if (anchor && fs.statSync(resolved).isFile() && resolved.endsWith('.md')) {
			const targetText = fs.readFileSync(resolved, 'utf8');
			const anchors = headingAnchors(targetText);
			if (!anchors.has(anchor.toLowerCase())) {
				// GitHub anchors can be customized; only warn for clearly invalid anchors when the
				// heading is absent. Existing external tooling uses generated anchors.
				errors.push(`${file}:${lineNumber}: missing heading anchor: ${target}`);
			}
		}
	}
}

if (wikiDir) {
	if (!fs.existsSync(wikiDir)) {
		errors.push(`wiki directory does not exist: ${wikiDir}`);
	} else {
		const walk = (dir) => {
			for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
				const full = path.join(dir, entry.name);
				if (entry.isDirectory()) walk(full);
				else if (entry.isFile() && /\.md$/.test(entry.name)) {
					const text = fs.readFileSync(full, 'utf8');
					for (const { label, pattern } of forbidden) {
						if (pattern.test(text)) {
							errors.push(
								`${path.relative(root, full)}: forbidden ${label} in generated Wiki page`,
							);
						}
					}
				}
			}
		};
		walk(wikiDir);
	}
}

if (errors.length > 0) {
	for (const error of errors) console.error(error);
	console.error(`\nDocumentation check failed with ${errors.length} error(s).`);
	process.exit(1);
}

console.log(`Documentation check passed (${files.length} repository files scanned).`);
