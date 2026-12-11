<script lang="ts">
	import { onMount } from 'svelte';
	import { SvelteSet } from 'svelte/reactivity';

	interface ReleaseOption {
		release_group: string | null;
		tracker: string;
		url: string;
		dual_audio: boolean;
	}

	interface CurrentGroup {
		name: string;
		sources: string[];
		source_mismatch: boolean;
		likely_matched: boolean;
	}

	interface SeriesRelease {
		shoko_series_id: number;
		name: string;
		anidb_id: number;
		anilist_id: number | null;
		shoko_url: string;
		releases_moe_url: string | null;
		current_release_groups: CurrentGroup[];
		has_entry: boolean;
		notes: string;
		best: ReleaseOption[];
		alt: ReleaseOption[];
	}

	type MatchStatus = 'best' | 'alt' | 'source_mismatch' | 'likely_matched' | 'mismatch' | 'unknown';

	function groupStatus(s: SeriesRelease, group: CurrentGroup): MatchStatus {
		const current = group.name.toLowerCase();
		const isBest = s.best.some((opt) => opt.release_group?.toLowerCase() === current);
		const isAlt = s.alt.some((opt) => opt.release_group?.toLowerCase() === current);
		if ((isBest || isAlt) && group.source_mismatch) return 'source_mismatch';
		if (isBest) return 'best';
		if (isAlt) return 'alt';
		if (group.likely_matched) return 'likely_matched';
		return s.has_entry ? 'mismatch' : 'unknown';
	}

	function matchStatus(s: SeriesRelease): MatchStatus {
		if (s.current_release_groups.length === 0) return 'unknown';
		const statuses = s.current_release_groups.map((g) => groupStatus(s, g));
		if (statuses.includes('best')) return 'best';
		if (statuses.includes('alt')) return 'alt';
		if (statuses.includes('source_mismatch')) return 'source_mismatch';
		if (statuses.includes('likely_matched')) return 'likely_matched';
		return statuses.includes('mismatch') ? 'mismatch' : 'unknown';
	}

	interface ReleasesResponse {
		status: 'ready' | 'refreshing' | 'computing';
		computed_at?: string;
		series: SeriesRelease[];
		count: number;
		error: string | null;
	}

	type FilterKey =
		'missing_entry' | 'mismatch' | 'source_mismatch' | 'likely_matched' | 'no_local_file';

	const filterOptions: { key: FilterKey; label: string }[] = [
		{ key: 'mismatch', label: 'Mismatch' },
		{ key: 'source_mismatch', label: 'Source mismatch' },
		{ key: 'likely_matched', label: 'Marked differently, but likely matched' },
		{ key: 'no_local_file', label: 'No local file' },
		{ key: 'missing_entry', label: 'Missing releases.moe entry' }
	];

	function matchesFilter(s: SeriesRelease, key: FilterKey): boolean {
		switch (key) {
			case 'missing_entry':
				return !s.has_entry;
			case 'mismatch':
				return matchStatus(s) === 'mismatch';
			case 'source_mismatch':
				return matchStatus(s) === 'source_mismatch';
			case 'likely_matched':
				return matchStatus(s) === 'likely_matched';
			case 'no_local_file':
				return s.current_release_groups.length === 0;
		}
	}

	let series = $state<SeriesRelease[]>([]);
	let searchText = $state('');
	let activeFilters = new SvelteSet<FilterKey>();
	let status = $state<'idle' | 'computing' | 'refreshing' | 'ready'>('idle');
	let computedAt = $state<string | null>(null);
	let isLoading = $state(true);
	let error = $state('');
	let refreshing = $state(false);

	let pollHandle: ReturnType<typeof setInterval> | null = null;

	function toggleFilter(key: FilterKey) {
		if (activeFilters.has(key)) {
			activeFilters.delete(key);
		} else {
			activeFilters.add(key);
		}
	}

	let filterCounts = $derived.by(() => {
		const counts: Record<FilterKey, number> = {
			missing_entry: 0,
			mismatch: 0,
			source_mismatch: 0,
			likely_matched: 0,
			no_local_file: 0
		};
		for (const s of series) {
			for (const key of filterOptions.map((o) => o.key)) {
				if (matchesFilter(s, key)) counts[key]++;
			}
		}
		return counts;
	});

	let filteredSeries = $derived.by(() => {
		const query = searchText.trim().toLowerCase();
		return series.filter((s) => {
			if (query && !s.name.toLowerCase().includes(query)) return false;
			if (activeFilters.size > 0 && ![...activeFilters].some((key) => matchesFilter(s, key))) {
				return false;
			}
			return true;
		});
	});

	const ALPHABET = ['#', ...Array.from({ length: 26 }, (_, i) => String.fromCharCode(65 + i))];

	function firstLetter(name: string): string {
		const ch = name.trim().charAt(0).toUpperCase();
		return ch >= 'A' && ch <= 'Z' ? ch : '#';
	}

	interface LetterGroup {
		letter: string;
		items: SeriesRelease[];
	}

	// Grouped (rather than just sorted) so each letter can get its own sticky header —
	// the anchor the letter scroll jumps to.
	let letterGroups = $derived.by(() => {
		const sorted = [...filteredSeries].sort((a, b) =>
			a.name.localeCompare(b.name, undefined, { sensitivity: 'base', numeric: true })
		);
		const groups: LetterGroup[] = [];
		for (const s of sorted) {
			const letter = firstLetter(s.name);
			const current = groups.at(-1);
			if (current && current.letter === letter) {
				current.items.push(s);
			} else {
				groups.push({ letter, items: [s] });
			}
		}
		return groups;
	});

	let availableLetters = $derived(new Set(letterGroups.map((g) => g.letter)));

	let listEl = $state<HTMLDivElement | null>(null);

	// Scroll the list container directly rather than scrollIntoView: the anchor is the group
	// wrapper (not the sticky header), and this leaves the page scroll position alone.
	function jumpToLetter(letter: string) {
		const target = document.getElementById(`letter-${letter}`);
		if (!listEl || !target) return;
		const top =
			target.getBoundingClientRect().top - listEl.getBoundingClientRect().top + listEl.scrollTop;
		listEl.scrollTo({ top, behavior: 'smooth' });
	}

	let withEntryCount = $derived(series.filter((s) => s.has_entry).length);
	let mismatchCount = $derived(filterCounts.mismatch);
	let isBusy = $derived(refreshing || status === 'refreshing' || status === 'computing');

	function schedulePoll() {
		if (pollHandle) return;
		pollHandle = setInterval(fetchReleases, 3000);
	}

	function stopPoll() {
		if (pollHandle) {
			clearInterval(pollHandle);
			pollHandle = null;
		}
	}

	async function fetchReleases() {
		try {
			const response = await fetch('/api/shoko-releases');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			const data: ReleasesResponse = await response.json();
			series = data.series;
			status = data.status;
			computedAt = data.computed_at ?? null;
			error = data.error ?? '';

			if (status === 'computing' || status === 'refreshing') {
				schedulePoll();
			} else {
				stopPoll();
			}
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to fetch releases dashboard';
		} finally {
			isLoading = false;
		}
	}

	async function triggerRefresh() {
		refreshing = true;
		try {
			await fetch('/api/shoko-releases/refresh', { method: 'POST' });
			status = 'refreshing';
			schedulePoll();
			await fetchReleases();
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to start refresh';
		} finally {
			refreshing = false;
		}
	}

	function formatComputedAt(value: string | null) {
		if (!value) return 'never';
		return new Date(value).toLocaleString();
	}

	onMount(() => {
		fetchReleases();
		return () => stopPoll();
	});
</script>

{#snippet releaseChip(opt: ReleaseOption, tier: 'best' | 'alt')}
	{@const label = opt.release_group ?? 'Unknown group'}
	{@const isLink = opt.url.startsWith('http')}
	{@const classes =
		'inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[0.7rem] font-medium ' +
		(tier === 'best'
			? 'border-[#c64f2c]/35 bg-[#c64f2c]/10 text-[#99391f]'
			: 'border-[#d8d2c5] bg-black/[0.02] text-[#565249]')}
	{#if isLink}
		<!-- eslint-disable-next-line svelte/no-navigation-without-resolve -- external tracker URL, not a SvelteKit route -->
		<a href={opt.url} target="_blank" rel="noreferrer" class={classes + ' hover:brightness-95'}>
			{label}
			<span class="opacity-60">{opt.tracker}</span>
			{#if opt.dual_audio}<span class="opacity-60">DA</span>{/if}
		</a>
	{:else}
		<span class={classes}>
			{label}
			<span class="opacity-60">{opt.tracker}</span>
			{#if opt.dual_audio}<span class="opacity-60">DA</span>{/if}
		</span>
	{/if}
{/snippet}

{#snippet currentGroupChip(s: SeriesRelease, group: CurrentGroup)}
	{@const statusVal = groupStatus(s, group)}
	{@const classes = {
		best: 'border-[#38664f]/35 bg-[#38664f]/10 text-[#264d3a]',
		alt: 'border-[#bdb6a9] bg-black/[0.02] text-[#565249]',
		source_mismatch: 'border-[#c99a3a]/45 bg-[#c99a3a]/12 text-[#8a6a1f]',
		likely_matched: 'border-[#7d6bb0]/40 bg-[#7d6bb0]/10 text-[#4f3f85]',
		mismatch: 'border-[#b33a2f]/35 bg-[#b33a2f]/10 text-[#812d24]',
		unknown: 'border-[#d8d2c5] bg-black/[0.02] text-[#9b968c]'
	}[statusVal]}
	{@const title =
		statusVal === 'source_mismatch'
			? 'Group matches a recommended release, but the source (e.g. Web vs BluRay) does not'
			: statusVal === 'likely_matched'
				? 'Marked differently, but likely matched — name doesn’t match a recommended release, but the source lines up (e.g. same group under a different tag)'
				: undefined}
	<span
		class="inline-flex items-center gap-1 rounded-full border px-2.5 py-1 text-[0.7rem] font-medium {classes}"
		{title}
	>
		{group.name}
		{#if group.sources.length}<span class="opacity-60">{group.sources.join('/')}</span>{/if}
		{#if statusVal === 'likely_matched'}<span class="opacity-70">≈</span>{/if}
	</span>
{/snippet}

<div class="page-shell">
	<header class="page-heading">
		<div>
			<p class="page-kicker">Anime library / {series.length} series tracked</p>
			<h1 class="page-title">Releases</h1>
			<p class="page-intro">
				Cross-reference the Shoko library against releases.moe's recommended releases. Spot missing
				SeaDex entries and see the Best / Alt release groups for each series at a glance.
			</p>
		</div>
		<button onclick={triggerRefresh} disabled={isBusy} class="button-primary" aria-busy={isBusy}>
			<svg
				class="size-4 {isBusy ? 'animate-spin' : ''}"
				viewBox="0 0 24 24"
				fill="none"
				aria-hidden="true"
				><path
					d="M20 11a8 8 0 1 0-2.34 5.66M20 5v6h-6"
					stroke="currentColor"
					stroke-width="1.5"
					stroke-linecap="round"
					stroke-linejoin="round"
				/></svg
			>{isBusy ? 'Refreshing…' : 'Refresh'}
		</button>
	</header>

	<div class="toolbar mb-4 !grid-cols-1">
		<div class="relative">
			<svg
				class="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-[#8a857b]"
				viewBox="0 0 24 24"
				fill="none"
				aria-hidden="true"
				><circle cx="11" cy="11" r="6.5" stroke="currentColor" stroke-width="1.5" /><path
					d="m16 16 4 4"
					stroke="currentColor"
					stroke-width="1.5"
				/></svg
			>
			<input type="text" bind:value={searchText} placeholder="Search series" class="!pl-10" />
		</div>
	</div>

	<div class="mb-4 flex flex-wrap items-center gap-2">
		{#each filterOptions as opt (opt.key)}
			{@const active = activeFilters.has(opt.key)}
			<button
				type="button"
				onclick={() => toggleFilter(opt.key)}
				aria-pressed={active}
				class="inline-flex items-center gap-1.5 rounded-full border px-3.5 py-1.5 text-xs font-medium transition-colors {active
					? 'border-[#24231f] bg-[#24231f] text-[#f7f4ed]'
					: 'border-[#bdb6a9] bg-transparent text-[#565249] hover:bg-[#ebe6dc]'}"
			>
				{opt.label}
				<span class="font-mono {active ? 'text-[#f7f4ed]/70' : 'text-[#9b968c]'}"
					>{filterCounts[opt.key]}</span
				>
			</button>
		{/each}
		{#if activeFilters.size > 0}
			<button
				type="button"
				onclick={() => activeFilters.clear()}
				class="text-xs text-[#8a857b] underline decoration-dotted underline-offset-2 hover:text-[#565249]"
			>
				Clear filters
			</button>
		{/if}
	</div>

	<p class="meta-line mb-8">
		Showing {filteredSeries.length} of {series.length} series • {withEntryCount} with a releases.moe entry
		• {mismatchCount} not on a recommended group • last computed {formatComputedAt(computedAt)}
	</p>

	{#if error}
		<div class="error-banner">
			<strong>Releases dashboard unavailable.</strong><span>{error}</span>
		</div>
	{/if}

	{#if isLoading || (status === 'computing' && series.length === 0)}
		<div class="space-y-px border-y border-[#d8d2c5] bg-[#d8d2c5]">
			{#each [0, 1, 2, 3, 4, 5] as index (index)}<div class="bg-[#f7f4ed] p-6">
					<div class="skeleton h-4 w-64"></div>
				</div>{/each}
		</div>
	{:else if filteredSeries.length === 0}
		<div class="empty-state">
			<h2>No matching series</h2>
			<p>Try a different search, or clear the active filters.</p>
		</div>
	{:else}
		<div class="grid grid-cols-[1fr_auto] gap-3">
			<div
				bind:this={listEl}
				class="custom-scroll max-h-[75dvh] overflow-y-auto border-y border-[#d8d2c5]"
			>
				{#each letterGroups as letterGroup (letterGroup.letter)}
					<!-- Wrapper is the scroll anchor and the sticky header's containing block, so each
					     header unpins as its own group scrolls away instead of stacking at the top. -->
					<section id={`letter-${letterGroup.letter}`}>
						<div
							class="sticky top-0 z-10 border-b border-[#d8d2c5] bg-[#f7f4ed]/95 px-2 py-1 font-mono text-[0.7rem] font-semibold tracking-wide text-[#9b968c] uppercase backdrop-blur-sm sm:px-4"
						>
							{letterGroup.letter}
						</div>
						<div class="divide-y divide-[#d8d2c5]">
							{#each letterGroup.items as s (s.shoko_series_id)}
								<article class="grid grid-cols-[1fr_auto] items-start gap-4 px-2 py-5 sm:px-4">
									<div class="min-w-0">
										<div class="flex flex-wrap items-center gap-2">
											<span class="font-semibold tracking-[-0.02em]">{s.name}</span>
										</div>
										<p class="mt-1 font-mono text-[0.65rem] text-[#9b968c]">
											AniDB {s.anidb_id}{#if s.anilist_id}
												• AniList {s.anilist_id}{/if}
										</p>

										<div class="mt-2 flex flex-wrap items-center gap-1.5">
											<span class="font-mono text-[0.62rem] tracking-wide text-[#9b968c] uppercase"
												>Current</span
											>
											{#if s.current_release_groups.length === 0}
												<span class="text-sm text-[#9b968c]">No local file found</span>
											{:else}
												{#each s.current_release_groups as group (group.name)}
													{@render currentGroupChip(s, group)}
												{/each}
											{/if}
										</div>

										{#if s.has_entry}
											<div class="mt-3 space-y-2.5">
												{#if s.best.length}
													<div class="flex flex-wrap items-center gap-1.5">
														<span
															class="font-mono text-[0.62rem] tracking-wide text-[#9b968c] uppercase"
															>Best</span
														>
														{#each s.best as opt (opt.url + opt.release_group)}
															{@render releaseChip(opt, 'best')}
														{/each}
													</div>
												{/if}
												{#if s.alt.length}
													<div class="flex flex-wrap items-center gap-1.5">
														<span
															class="font-mono text-[0.62rem] tracking-wide text-[#9b968c] uppercase"
															>Alt</span
														>
														{#each s.alt as opt (opt.url + opt.release_group)}
															{@render releaseChip(opt, 'alt')}
														{/each}
													</div>
												{/if}
											</div>
											{#if s.notes}
												<p class="mt-2 text-sm text-[#77736a] italic">{s.notes}</p>
											{/if}
										{:else}
											<p class="mt-3 text-sm text-[#9b968c]">
												No releases.moe entry{#if !s.anilist_id}
													— no AniList mapping found for this series{/if}
											</p>
										{/if}
									</div>

									<div class="flex shrink-0 flex-col items-end gap-2">
										<!-- eslint-disable svelte/no-navigation-without-resolve -- external server URLs, not SvelteKit routes -->
										<a
											href={s.shoko_url}
											target="_blank"
											rel="noreferrer"
											class="button-secondary !min-h-0 !px-2.5 !py-1.5 text-xs">Shoko</a
										>
										{#if s.releases_moe_url}
											<a
												href={s.releases_moe_url}
												target="_blank"
												rel="noreferrer"
												class="button-secondary !min-h-0 !px-2.5 !py-1.5 text-xs">releases.moe</a
											>
										{/if}
										<!-- eslint-enable svelte/no-navigation-without-resolve -->
									</div>
								</article>
							{/each}
						</div>
					</section>
				{/each}
			</div>

			<nav
				aria-label="Jump to letter"
				class="hidden shrink-0 flex-col items-center justify-between self-stretch py-2 font-mono text-[0.62rem] font-medium sm:flex"
			>
				{#each ALPHABET as letter (letter)}
					{@const enabled = availableLetters.has(letter)}
					<button
						type="button"
						disabled={!enabled}
						onclick={() => jumpToLetter(letter)}
						class="flex h-[1.05em] w-4 items-center justify-center rounded-sm leading-none transition-colors {enabled
							? 'text-[#565249] hover:bg-[#ebe6dc] hover:text-[#24231f]'
							: 'cursor-default text-[#d8d2c5]'}"
					>
						{letter}
					</button>
				{/each}
			</nav>
		</div>
	{/if}
</div>

<style>
	.custom-scroll {
		scrollbar-width: thin;
		scrollbar-color: #c8c0b0 transparent;
	}
	.custom-scroll::-webkit-scrollbar {
		width: 10px;
	}
	.custom-scroll::-webkit-scrollbar-track {
		background: transparent;
	}
	.custom-scroll::-webkit-scrollbar-thumb {
		background-color: #c8c0b0;
		background-clip: padding-box;
		border: 2px solid transparent;
		border-radius: 999px;
	}
	.custom-scroll::-webkit-scrollbar-thumb:hover {
		background-color: #a89f8d;
	}
</style>
