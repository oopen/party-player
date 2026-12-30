#!/usr/bin/env node
// Build the GitHub Wiki mirror from canonical repository documentation.
//
// Usage:
//   node scripts/sync-wiki.mjs [--stage | --push] [--remote <wiki-git-url>]
//
// Canonical sources:
//   docs/users/*.md -> Wiki user guides
//   CONTRIBUTING.md -> Contributing wiki page
//   docs/wiki/Home.md -> Home wiki page template
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const root = path.resolve(import.meta.dirname, '..');
const stageDir = path.join(root, 'build', 'wiki');
const args = process.argv.slice(2);
let mode = 'stage';
let remoteOverride = null;
for (let i = 0; i < args.length; i += 1) {
	if (args[i] === '--stage') mode = 'stage';
	else if (args[i] === '--push') mode = 'push';
	else if (args[i] === '--remote') remoteOverride = args[++i] ?? null;
	else if (args[i] === '-h' || args[i] === '--help') {
		console.log('Usage: node scripts/sync-wiki.mjs [--stage | --push] [--remote <wiki-git-url>]');
		process.exit(0);
	} else {
		console.error(`Unknown argument: ${args[i]}`);
		process.exit(2);
	}
}

const repoSlug = 'oOpen/party-player';
const branch = 'main';
const repoUrl = `https://github.com/${repoSlug}`;
const rawBase = `https://raw.githubusercontent.com/${repoSlug}/${branch}`;

const sources = [
	{ source: 'docs/wiki/Home.md', page: 'Home.md' },
	{ source: 'docs/users/install.md', page: 'Installation.md' },
	{ source: 'docs/users/host-guide.md', page: 'Host-Guide.md' },
	{ source: 'docs/users/guest-guide.md', page: 'Guest-Guide.md' },
	{ source: 'docs/users/updates.md', page: 'Updates.md' },
	{ source: 'docs/users/support.md', page: 'Support.md' },
	{ source: 'docs/users/faq.md', page: 'FAQ.md' },
	{ source: 'CONTRIBUTING.md', page: 'Contributing.md' },
];

const pageByRepoPath = new Map(
	sources.map(({ source, page }) => [source, page.replace(/\.md$/, '')]),
);

for (const { source } of sources) {
	if (!fs.existsSync(path.join(root, source))) {
		console.error(`Missing Wiki source: ${source}`);
		process.exit(1);
	}
}

function splitTarget(target) {
	const hashIndex = target.indexOf('#');
	if (hashIndex === -1) return [target, ''];
	return [target.slice(0, hashIndex), target.slice(hashIndex)];
}

function resolveRepoPath(sourceFile, target) {
	const [rawPath] = splitTarget(target);
	if (!rawPath) return null;
	let decoded = rawPath;
	try {
		decoded = decodeURIComponent(rawPath);
	} catch {
		// Keep raw path.
	}
	const full = decoded.startsWith('/')
		? path.join(root, decoded.slice(1))
		: path.resolve(path.dirname(path.join(root, sourceFile)), decoded);
	const rel = path.relative(root, full).split(path.sep).join('/');
	if (rel.startsWith('..') || path.isAbsolute(rel)) return null;
	return rel;
}

function rewriteLinks(text, sourceFile) {
	return text.replace(
		/!?\[([^\]]*)\]\(([^)\s]+)(\s+"[^"]*")?\)/g,
		(match, label, target, title = '') => {
			if (
				!target ||
				target.startsWith('#') ||
				target.startsWith('http://') ||
				target.startsWith('https://') ||
				target.startsWith('mailto:') ||
				target.startsWith('data:')
			) {
				return match;
			}
			const [rawPath, anchor] = splitTarget(target);
			const rel = resolveRepoPath(sourceFile, rawPath);
			if (!rel) return match;
			const isImage = match.startsWith('!');
			const page = pageByRepoPath.get(rel);
			let rewritten;
			if (page) {
				rewritten = `${page}${anchor}`;
			} else {
				if (!fs.existsSync(path.join(root, rel))) {
					throw new Error(`Broken Wiki source link in ${sourceFile}: ${target}`);
				}
				const url = isImage ? `${rawBase}/${rel}` : `${repoUrl}/blob/${branch}/${rel}`;
				rewritten = `${url}${anchor}`;
			}
			return `${isImage ? '!' : ''}[${label}](${rewritten}${title})`;
		},
	);
}

function buildPages() {
	const pages = new Map();
	for (const { source, page } of sources) {
		const text = fs.readFileSync(path.join(root, source), 'utf8');
		const rewritten = rewriteLinks(text, source).trimEnd();
		pages.set(page, `${rewritten}\n`);
	}
	const sidebar = [
		'**Party Player**',
		'',
		'- [Home](Home)',
		'- [Installation](Installation)',
		'- [Host Guide](Host-Guide)',
		'- [Guest Guide](Guest-Guide)',
		'- [Updates](Updates)',
		'- [Support](Support)',
		'- [FAQ](FAQ)',
		'- [Contributing](Contributing)',
		'',
		'---',
		'',
		`[Source code](${repoUrl}) · [Issues](${repoUrl}/issues)`,
		'',
	].join('\n');
	const footer = [
		'---',
		'',
		`Party Player is free software licensed under [AGPL-3.0-or-later](${repoUrl}/blob/${branch}/LICENSE).`,
		`This Wiki is generated from the repository documentation; edit the source docs in [docs/users](${repoUrl}/tree/${branch}/docs/users) or [CONTRIBUTING.md](${repoUrl}/blob/${branch}/CONTRIBUTING.md).`,
		'',
	].join('\n');
	pages.set('_Sidebar.md', sidebar);
	pages.set('_Footer.md', footer);
	return pages;
}

function assertSafe(content, page) {
	const forbidden = [
		new RegExp(`(?:${['~', 'src/'].join('/')}|/${'home'}/)`),
		new RegExp(
			`(?:${['oOpen', 'apps', 'keys'].join('-')}|${['my', 'app', 'keys'].join('-')})`,
			'i',
		),
		/-----BEGIN (?:OPENSSH |RSA |EC |DSA )?PRIVATE KEY-----/,
	];
	for (const pattern of forbidden) {
		if (pattern.test(content)) {
			throw new Error(`Forbidden content detected in generated Wiki page ${page}`);
		}
	}
}

const pages = buildPages();
for (const [page, content] of pages) assertSafe(content, page);

fs.rmSync(stageDir, { recursive: true, force: true });
fs.mkdirSync(stageDir, { recursive: true });
for (const [page, content] of pages) {
	fs.writeFileSync(path.join(stageDir, page), content);
}
console.log(`Built Wiki staging area: ${path.relative(root, stageDir)} (${pages.size} files)`);

if (mode === 'stage') {
	process.exit(0);
}

function getRemote() {
	if (remoteOverride) return remoteOverride;
	const origin = execFileSync('git', ['remote', 'get-url', 'origin'], {
		cwd: root,
		encoding: 'utf8',
	}).trim();
	if (!origin.endsWith('.git')) throw new Error(`Cannot derive Wiki remote from origin: ${origin}`);
	return origin.replace(/\.git$/, '.wiki.git');
}

const remote = getRemote();
const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'party-player-wiki-'));
try {
	console.log(`Cloning Wiki remote: ${remote}`);
	try {
		execFileSync('git', ['clone', '--depth', '1', remote, tempDir], {
			cwd: root,
			stdio: 'inherit',
		});
	} catch {
		console.error(
			`\nCould not clone the GitHub Wiki repository (${remote}).\n` +
				'GitHub creates a wiki repository only after the first page exists. Open the repository Wiki ' +
				'on GitHub, create the first page (for example "Home"), then run this command again.',
		);
		process.exit(1);
	}

	for (const entry of fs.readdirSync(tempDir)) {
		if (entry === '.git') continue;
		fs.rmSync(path.join(tempDir, entry), { recursive: true, force: true });
	}
	for (const [page, content] of pages) {
		fs.writeFileSync(path.join(tempDir, page), content);
	}
	execFileSync('git', ['add', '-A'], { cwd: tempDir, stdio: 'inherit' });
	const status = execFileSync('git', ['status', '--porcelain'], {
		cwd: tempDir,
		encoding: 'utf8',
	}).trim();
	if (!status) {
		console.log('Wiki mirror is already up to date.');
		process.exit(0);
	}
	execFileSync(
		'git',
		['commit', '-m', 'docs: sync wiki from repository documentation'],
		{ cwd: tempDir, stdio: 'inherit' },
	);
	execFileSync('git', ['push', 'origin', 'HEAD'], { cwd: tempDir, stdio: 'inherit' });
	console.log('Wiki mirror updated.');
} finally {
	fs.rmSync(tempDir, { recursive: true, force: true });
}
