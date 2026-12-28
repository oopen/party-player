#!/usr/bin/env node
// Verify every application version manifest and the Android versionCode agree.
import path from 'node:path';
import { collectVersionErrors, readVersions } from './version-lib.mjs';

const root = path.resolve(import.meta.dirname, '..');
const state = readVersions(root);
const errors = collectVersionErrors(state);
if (errors.length > 0) {
	for (const error of errors) console.error(error);
	console.error(`\nVersion check failed with ${errors.length} error(s).`);
	process.exit(1);
}
const androidNote =
	state.androidVersionCode === null
		? 'Android generated properties not present (skipped)'
		: `Android versionCode ${state.androidVersionCode}`;
console.log(`Version check passed: ${state.workspaceVersion} (${androidNote}).`);
