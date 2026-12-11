import tailwindcss from '@tailwindcss/vite';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

// Polling is required where inotify does not cross the mount (the `just up-dev`
// container, Docker Desktop, a network filesystem) and is wasted CPU everywhere
// else, so it is opt-in rather than always on.
const usePolling = process.env.VITE_USE_POLLING === 'true';

export default defineConfig({
	plugins: [tailwindcss(), sveltekit()],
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
