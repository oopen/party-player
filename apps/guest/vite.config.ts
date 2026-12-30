import tailwindcss from '@tailwindcss/vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vite';
import { guestPwaPlugin } from './vite-plugins/pwa';

const rootDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(rootDir, '../..');
const outDir = path.resolve(repoRoot, 'build/guest');
const packageJson = JSON.parse(readFileSync(path.resolve(rootDir, 'package.json'), 'utf8')) as {
	version?: string;
};
const version = packageJson.version ?? '0.1.2';

export default defineConfig({
	root: rootDir,
	base: './',
	plugins: [
		tailwindcss(),
		svelte(),
		guestPwaPlugin({
			version,
			outDir
		})
	],
	build: {
		outDir,
		emptyOutDir: true,
		manifest: true,
		sourcemap: false,
		cssCodeSplit: true,
		assetsDir: 'assets',
		target: 'es2020',
		rollupOptions: {
			input: {
				guest: path.resolve(rootDir, 'index.html'),
				screen: path.resolve(rootDir, 'screen.html')
			},
			output: {
				entryFileNames: 'assets/[name]-[hash].js',
				chunkFileNames: 'assets/[name]-[hash].js',
				assetFileNames: 'assets/[name]-[hash][extname]'
			}
		}
	},
	server: {
		port: 5174,
		clearScreen: false
	}
});
