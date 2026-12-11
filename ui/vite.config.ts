import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

// Polling is required where inotify does not cross the mount (the `just up-dev`
// container, Docker Desktop, a network filesystem) and is wasted CPU everywhere
// else, so it is opt-in rather than always on.
const usePolling = process.env.VITE_USE_POLLING === 'true';

export default defineConfig({
	plugins: [
		tailwindcss(),
		sveltekit({
			preprocess: vitePreprocess(),
			// A single-page app: the Rust server serves build/ and falls back to
			// index.html for every route it does not have a file for.
			adapter: adapter({
				pages: 'build',
				assets: 'build',
				fallback: 'index.html',
				precompress: false,
				strict: true
			})
		})
	],
	server: {
		watch: {
			usePolling,
			interval: 250,
			// A production build writes into these, and without the exclusion the
			// dev server fires a full reload for every file the build emits.
			ignored: ['**/build/**', '**/.svelte-kit/output/**', '**/.svelte-kit/generated/**']
		}
	}
});
