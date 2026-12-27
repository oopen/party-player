#!/usr/bin/env node
// Recursively hash release files in a directory and write SHA256SUMS.
// Usage: node scripts/generate-checksums.mjs <dir> [output-name]
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(process.argv[2] ?? 'dist');
const outputName = process.argv[3] ?? 'SHA256SUMS';
const files = [];

function walk(dir, prefix = '') {
	for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
		if (entry.name.startsWith('SHA256SUMS')) continue;
		const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
		const full = path.join(dir, entry.name);
		if (entry.isDirectory()) walk(full, rel);
		else if (entry.isFile()) files.push(rel);
	}
}

walk(root);
files.sort();
const lines = files.map((rel) => {
	const hash = crypto
		.createHash('sha256')
		.update(fs.readFileSync(path.join(root, rel)))
		.digest('hex');
	return `${hash}  ${rel}`;
});
fs.writeFileSync(path.join(root, outputName), `${lines.join('\n')}\n`);
console.log(`Wrote ${path.join(root, outputName)} (${files.length} files)`);
