<script lang="ts">
	import { onMount } from 'svelte';

	interface Emoji {
		id: string;
		name: string;
		animated: boolean;
		url: string;
		guild_id: string;
		guild_name: string;
	}

	interface EmojisResponse {
		emojis: Emoji[];
		count: number;
	}

	let emojis = $state<Emoji[]>([]);
	let filteredEmojis = $state<Emoji[]>([]);
	let searchText = $state('');
	let selectedGuild = $state('All');
	let guilds = $state<string[]>(['All']);
	let animatedFilter = $state<'all' | 'animated' | 'static'>('all');
	let sortBy = $state<'name-asc' | 'name-desc'>('name-asc');
	let isLoading = $state(true);
	let error = $state('');
	let copiedId = $state('');

	// Track previous filter values to avoid unnecessary updates
	let prevFilters = {
		searchText: '',
		selectedGuild: 'All',
		animatedFilter: 'all' as 'all' | 'animated' | 'static',
		sortBy: 'name-asc' as 'name-asc' | 'name-desc',
		emojisLength: 0
	};

	function updateFilteredEmojis() {
		let filtered = emojis;

		// Filter by guild
		if (selectedGuild !== 'All') {
			filtered = filtered.filter((emoji) => emoji.guild_name === selectedGuild);
		}

		// Filter by animated
		if (animatedFilter === 'animated') {
			filtered = filtered.filter((emoji) => emoji.animated);
		} else if (animatedFilter === 'static') {
			filtered = filtered.filter((emoji) => !emoji.animated);
		}

		// Filter by search text
		if (searchText.trim()) {
			const search = searchText.toLowerCase();
			filtered = filtered.filter((emoji) => emoji.name.toLowerCase().includes(search));
		}

		// Sort
		if (sortBy === 'name-asc') {
			filtered = [...filtered].sort((a, b) => a.name.localeCompare(b.name));
		} else if (sortBy === 'name-desc') {
			filtered = [...filtered].sort((a, b) => b.name.localeCompare(a.name));
		}

		filteredEmojis = filtered;

		// Update previous values
		prevFilters = {
			searchText,
			selectedGuild,
			animatedFilter,
			sortBy,
			emojisLength: emojis.length
		};
	}

	$effect(() => {
		// Only update if something actually changed
		if (
			searchText !== prevFilters.searchText ||
			selectedGuild !== prevFilters.selectedGuild ||
			animatedFilter !== prevFilters.animatedFilter ||
			sortBy !== prevFilters.sortBy ||
			emojis.length !== prevFilters.emojisLength
		) {
			updateFilteredEmojis();
		}
	});

	async function fetchEmojis() {
		isLoading = true;
		error = '';
		try {
			const response = await fetch('/api/emojis');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			const data: EmojisResponse = await response.json();
			emojis = data.emojis;

			// Extract unique guilds
			const uniqueGuilds = [...new Set(data.emojis.map((emoji) => emoji.guild_name))];
			guilds = ['All', ...uniqueGuilds.sort()];
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to fetch emojis';
			console.error('Error fetching emojis:', e);
		} finally {
			isLoading = false;
		}
	}

	async function copyToClipboard(emoji: Emoji) {
		await navigator.clipboard.writeText(emoji.id);
		copiedId = emoji.id;
		setTimeout(() => {
			if (copiedId === emoji.id) copiedId = '';
		}, 1500);
	}

	onMount(() => {
		fetchEmojis();
	});
</script>

<div class="page-shell">
	<header class="page-heading">
		<div>
			<p class="page-kicker">Asset library / {emojis.length} items</p>
			<h1 class="page-title">Emojis</h1>
			<p class="page-intro">
				Browse custom assets across connected servers. Select any tile to copy its Discord
				identifier.
			</p>
		</div>
	</header>

	<div class="toolbar mb-4">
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
			<input type="text" bind:value={searchText} placeholder="Search emoji names" class="!pl-10" />
		</div>
		<select bind:value={selectedGuild} aria-label="Filter by server">
			{#each guilds as guild (guild)}
				<option value={guild}>{guild}</option>
			{/each}
		</select>
		<select bind:value={animatedFilter} aria-label="Filter by animation">
			<option value="all">All Types</option>
			<option value="animated">Animated Only</option>
			<option value="static">Static Only</option>
		</select>
		<select bind:value={sortBy} aria-label="Sort emojis">
			<option value="name-asc">Name (A-Z)</option>
			<option value="name-desc">Name (Z-A)</option>
		</select>
	</div>
	<p class="meta-line mb-8">Showing {filteredEmojis.length} of {emojis.length} assets</p>
	{#if error}<div class="error-banner">
			<strong>Emoji library unavailable.</strong><span>{error}</span>
		</div>{/if}
	{#if isLoading}
		<div
			class="grid grid-cols-2 gap-px overflow-hidden border border-[#d8d2c5] bg-[#d8d2c5] sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-6 xl:grid-cols-8"
		>
			{#each [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15] as index (index)}<div
					class="grid aspect-square place-items-center bg-[#f7f4ed]"
				>
					<div class="skeleton size-12 rounded-md"></div>
				</div>{/each}
		</div>
	{:else if filteredEmojis.length === 0}
		<div class="empty-state">
			<h2>No matching emojis</h2>
			<p>Adjust the name, server, or animation filters.</p>
		</div>
	{:else}
		<div
			class="stagger-in grid grid-cols-2 gap-px overflow-hidden border border-[#d8d2c5] bg-[#d8d2c5] sm:grid-cols-3 md:grid-cols-4 lg:grid-cols-6 xl:grid-cols-8"
		>
			{#each filteredEmojis as emoji, index (emoji.id)}
				<button
					style="--index: {index}"
					onclick={() => copyToClipboard(emoji)}
					class="group relative flex aspect-square min-w-0 flex-col items-center justify-center gap-4 bg-[#f7f4ed] p-3 transition-colors duration-300 hover:bg-white active:bg-[#ebe7de]"
					title="Copy {emoji.name} identifier"
				>
					<img
						src={emoji.url}
						alt="{emoji.name} custom emoji"
						class="size-12 object-contain transition-transform duration-300 group-hover:-translate-y-1 group-hover:scale-110"
						loading="lazy"
						decoding="async"
					/>
					<span class="w-full truncate font-mono text-[0.65rem] text-[#656158]">:{emoji.name}:</span
					>
					{#if emoji.animated}<span
							class="absolute top-2 right-2 border border-[#c64f2c]/30 px-1.5 py-0.5 font-mono text-[0.52rem] tracking-wide text-[#c64f2c] uppercase"
							>GIF</span
						>{/if}
					{#if copiedId === emoji.id}<span
							class="absolute inset-x-2 bottom-2 bg-[#24231f] py-1 font-mono text-[0.58rem] text-[#f7f4ed]"
							>Copied</span
						>{/if}
				</button>
			{/each}
		</div>
	{/if}
</div>
