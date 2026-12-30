#!/usr/bin/env node
// Validate public funding configuration, curated contributor/supporter data,
// privacy constraints, URL allowlists, secret patterns and FUNDING.yml parity.
//
// Schemas and helper functions live in scripts/funding-lib.mjs.
// Usage:
//   node scripts/check-funding.mjs
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
	collectFundingErrors,
	parseFundingYaml,
	validateChannelUrl,
	validateConfigData,
	validateContributorsData,
	validateFundingParity,
	validatePublicProfileUrl,
	validateSupportersData,
	validateSupporterUrl
} from './funding-lib.mjs';

export {
	collectFundingErrors,
	parseFundingYaml,
	validateChannelUrl,
	validateConfigData,
	validateContributorsData,
	validateFundingParity,
	validatePublicProfileUrl,
	validateSupportersData,
	validateSupporterUrl
};

const root = path.resolve(import.meta.dirname, '..');
const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);

if (isMain) {
	const args = process.argv.slice(2);
	if (args.includes('-h') || args.includes('--help')) {
		console.log('Usage: node scripts/check-funding.mjs');
		process.exit(0);
	}
	if (args.length > 0) {
		console.error(`Unknown argument: ${args[0]}`);
		process.exit(2);
	}
	const { errors, summary } = collectFundingErrors(root);
	if (errors.length > 0) {
		for (const error of errors) console.error(error);
		console.error(`\nFunding check failed with ${errors.length} error(s).`);
		process.exit(1);
	}
	console.log(
		`Funding check passed (${summary.declaredChannels} declared channel(s), ` +
			`${summary.configuredChannels} configured, ${summary.contributors} contributor(s), ` +
			`${summary.supporters} supporter(s)).`
	);
}
