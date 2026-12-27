import tailwindcss from '@tailwindcss/vite';
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	plugins: [
		tailwindcss(),
		sveltekit({
			compilerOptions: {
				// Force runes mode for the project, except for libraries. Can be removed in svelte 6.
				runes: ({ filename }) =>
					filename.split(/[/\\]/).includes('node_modules') ? undefined : true
			},
			// Tauri requires a static SPA build (see Tauri SvelteKit guide).
			adapter: adapter({ fallback: 'index.html' })
		})
	],
	// Tauri expects a fixed dev port and should not clear its own output.
	server: { port: 5173, strictPort: true },
	clearScreen: false
});
