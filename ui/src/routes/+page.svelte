<script lang="ts">
	import { onMount } from 'svelte';
	import { resolve } from '$app/paths';

	interface Stats {
		servers: number;
		commands_24h: number;
		tags: number;
		emojis: number;
	}

	let stats = $state<Stats | null>(null);
	let isLoading = $state(true);
	let error = $state('');

	async function fetchStats() {
		isLoading = true;
		error = '';
		try {
			const response = await fetch('/api/stats');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			stats = await response.json();
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to fetch stats';
			console.error('Error fetching stats:', e);
		} finally {
			isLoading = false;
		}
	}

	onMount(() => {
		fetchStats();
		// Auto-refresh every 30 seconds
		const interval = setInterval(fetchStats, 30000);
		return () => clearInterval(interval);
	});
</script>

<div class="page-shell">
	<section class="grid gap-12 lg:grid-cols-[1.2fr_0.8fr] lg:items-end lg:gap-20">
		<div>
			<p class="page-kicker">System overview / live</p>
			<h1 class="page-title max-w-[10ch]">A clear view of the bot.</h1>
			<p class="page-intro">
				Monitor RinBot’s footprint, inspect recent activity, and move directly into the tools that
				keep your communities running.
			</p>
		</div>
		<div class="border-l-2 border-[#c64f2c] pl-5">
			<div class="flex items-center gap-3 text-sm font-medium">
				<span class="status-dot"></span>Telemetry connected
			</div>
			<p class="meta-line mt-2">Refresh interval / 30 seconds</p>
		</div>
	</section>

	{#if error}
		<div class="error-banner mt-10"><strong>Stats unavailable.</strong><span>{error}</span></div>
	{/if}

	<section class="mt-12 border-y border-[#cfc8bb] lg:mt-20" aria-label="Bot statistics">
		{#if isLoading && !stats}
			<div class="grid md:grid-cols-2 lg:grid-cols-4">
				{#each [0, 1, 2, 3] as index (index)}
					<div class="min-h-44 border-b border-[#d8d2c5] p-6 md:border-r lg:border-b-0">
						<div class="skeleton h-3 w-24 rounded-sm"></div>
						<div class="skeleton mt-12 h-12 w-20 rounded-sm"></div>
					</div>
				{/each}
			</div>
		{:else if stats}
			<div class="stagger-in grid md:grid-cols-2 lg:grid-cols-[1.35fr_1fr_1fr_1fr]">
				<div
					style="--index: 0"
					class="relative min-h-52 overflow-hidden border-b border-[#d8d2c5] bg-[#24231f] p-7 text-[#f7f4ed] md:border-r lg:border-b-0"
				>
					<p class="font-mono text-[0.65rem] tracking-[0.15em] text-[#b9b3a8] uppercase">
						Connected servers
					</p>
					<p
						class="mt-8 font-mono text-6xl font-medium tracking-[-0.07em] tabular-nums sm:text-7xl"
					>
						{stats.servers}
					</p>
					<div
						class="absolute -right-5 -bottom-9 size-36 rounded-full border border-[#f7f4ed]/15"
					></div>
				</div>
				<div
					style="--index: 1"
					class="min-h-52 border-b border-[#d8d2c5] p-7 md:border-r lg:border-b-0"
				>
					<p class="font-mono text-[0.65rem] tracking-[0.15em] text-[#77736a] uppercase">
						Commands / 24h
					</p>
					<p class="mt-12 font-mono text-5xl font-medium tracking-[-0.06em] tabular-nums">
						{stats.commands_24h}
					</p>
				</div>
				<div
					style="--index: 2"
					class="min-h-52 border-b border-[#d8d2c5] p-7 md:border-r lg:border-b-0"
				>
					<p class="font-mono text-[0.65rem] tracking-[0.15em] text-[#77736a] uppercase">
						Saved tags
					</p>
					<p class="mt-12 font-mono text-5xl font-medium tracking-[-0.06em] tabular-nums">
						{stats.tags}
					</p>
				</div>
				<div style="--index: 3" class="min-h-52 p-7">
					<p class="font-mono text-[0.65rem] tracking-[0.15em] text-[#77736a] uppercase">
						Custom emojis
					</p>
					<p class="mt-12 font-mono text-5xl font-medium tracking-[-0.06em] tabular-nums">
						{stats.emojis}
					</p>
				</div>
			</div>
		{/if}
	</section>

	<section class="mt-16 grid gap-8 lg:grid-cols-[0.4fr_1fr] lg:gap-20">
		<div>
			<p class="page-kicker">Workspaces</p>
			<h2 class="mt-3 text-2xl font-semibold tracking-[-0.035em]">Go where the work is.</h2>
		</div>
		<div class="divide-y divide-[#cfc8bb] border-t border-[#cfc8bb]">
			{#each [{ index: '01', name: 'Logging', description: 'Read and filter the live runtime stream.', href: '/logging' as const }, { index: '02', name: 'Commands', description: 'Browse every available bot command.', href: '/commands' as const }, { index: '03', name: 'Emojis', description: 'Find and copy assets across servers.', href: '/emojis' as const }, { index: '04', name: 'Tags', description: 'Create and maintain reusable responses.', href: '/tags' as const }, { index: '05', name: 'History', description: 'Review recent command executions.', href: '/history' as const }] as item (item.href)}
				<a
					href={resolve(item.href)}
					class="group grid grid-cols-[2.5rem_1fr_auto] items-center gap-4 py-5 transition-colors hover:text-[#c64f2c]"
				>
					<span class="font-mono text-[0.65rem] text-[#8a857b]">{item.index}</span>
					<span
						><span class="block text-lg font-semibold tracking-[-0.02em]">{item.name}</span><span
							class="mt-1 block text-sm text-[#77736a]">{item.description}</span
						></span
					>
					<svg
						class="size-5 transition-transform duration-300 group-hover:translate-x-1"
						viewBox="0 0 24 24"
						fill="none"
						aria-hidden="true"
						><path d="M5 12h14m-5-5 5 5-5 5" stroke="currentColor" stroke-width="1.5" /></svg
					>
				</a>
			{/each}
		</div>
	</section>
</div>
