<script lang="ts">
	import { onMount } from 'svelte';
	import { marked } from 'marked';
	import DOMPurify from 'dompurify';

	interface Command {
		name: string;
		description: string;
		category: string;
		usage: string;
	}

	interface CommandsResponse {
		commands: Command[];
		count: number;
	}

	let commands = $state<Command[]>([]);
	let filteredCommands = $state<Command[]>([]);
	let searchText = $state('');
	let selectedCategory = $state('All');
	let categories = $state<string[]>(['All']);
	let isLoading = $state(true);
	let error = $state('');

	// Configure marked to use GitHub Flavored Markdown
	marked.setOptions({
		breaks: true,
		gfm: true
	});

	function renderMarkdown(markdown: string): string {
		const html = marked(markdown) as string;
		return DOMPurify.sanitize(html);
	}

	async function fetchCommands() {
		isLoading = true;
		error = '';
		try {
			const response = await fetch('/api/commands');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			const data: CommandsResponse = await response.json();
			commands = data.commands;
			filteredCommands = data.commands;

			// Extract unique categories
			const uniqueCategories = [...new Set(data.commands.map((cmd) => cmd.category))];
			categories = ['All', ...uniqueCategories.sort()];
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to fetch commands';
			console.error('Error fetching commands:', e);
		} finally {
			isLoading = false;
		}
	}

	function handleFilter() {
		let filtered = commands;

		// Filter by category
		if (selectedCategory !== 'All') {
			filtered = filtered.filter((cmd) => cmd.category === selectedCategory);
		}

		// Filter by search text
		if (searchText.trim()) {
			const search = searchText.toLowerCase();
			filtered = filtered.filter(
				(cmd) =>
					cmd.name.toLowerCase().includes(search) ||
					cmd.description.toLowerCase().includes(search) ||
					cmd.usage.toLowerCase().includes(search)
			);
		}

		filteredCommands = filtered;
	}

	onMount(() => {
		fetchCommands();
	});

	$effect(() => {
		handleFilter();
	});
</script>

<div class="page-shell">
	<header class="page-heading">
		<div>
			<p class="page-kicker">Reference / {commands.length} total</p>
			<h1 class="page-title">Commands</h1>
			<p class="page-intro">
				Search RinBot’s command surface by name, purpose, usage, or category.
			</p>
		</div>
	</header>

	<div class="toolbar mb-4 !grid-cols-1 md:!grid-cols-[1fr_14rem]">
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
			<input
				type="text"
				bind:value={searchText}
				placeholder="Search name, description, or usage"
				class="!pl-10"
			/>
		</div>
		<select bind:value={selectedCategory} aria-label="Filter by category">
			{#each categories as category (category)}
				<option value={category}>{category}</option>
			{/each}
		</select>
	</div>
	<p class="meta-line mb-8">Showing {filteredCommands.length} of {commands.length} commands</p>

	{#if error}<div class="error-banner">
			<strong>Commands unavailable.</strong><span>{error}</span>
		</div>{/if}

	{#if isLoading}
		<div class="grid gap-px overflow-hidden border border-[#d8d2c5] bg-[#d8d2c5] lg:grid-cols-2">
			{#each [0, 1, 2, 3, 4, 5] as index (index)}<div class="bg-[#f7f4ed] p-6">
					<div class="skeleton h-5 w-32"></div>
					<div class="skeleton mt-5 h-3 w-full"></div>
					<div class="skeleton mt-2 h-3 w-2/3"></div>
				</div>{/each}
		</div>
	{:else if filteredCommands.length === 0}
		<div class="empty-state">
			<h2>No matching commands</h2>
			<p>Try a broader search or choose a different category.</p>
		</div>
	{:else}
		<div
			class="stagger-in grid gap-px overflow-hidden border border-[#d8d2c5] bg-[#d8d2c5] lg:grid-cols-2"
		>
			{#each filteredCommands as command, index (command.name)}
				<article
					style="--index: {index}"
					class="group bg-[#f7f4ed]/95 p-5 transition-colors duration-300 hover:bg-white sm:p-7"
				>
					<div class="mb-5 flex items-start justify-between gap-4">
						<div>
							<p class="font-mono text-[0.62rem] tracking-[0.13em] text-[#c64f2c] uppercase">
								{command.category}
							</p>
							<h2 class="mt-2 text-xl font-semibold tracking-[-0.03em]">/{command.name}</h2>
						</div>
						<span class="mt-1 font-mono text-[0.62rem] text-[#9b968c]"
							>{String(index + 1).padStart(2, '0')}</span
						>
					</div>
					<code
						class="inline-block max-w-full overflow-x-auto rounded-[0.25rem] bg-[#ebe7de] px-2.5 py-1.5 font-mono text-xs text-[#656158]"
						>{command.usage}</code
					>
					<div class="prose mt-5 max-w-none text-sm leading-relaxed text-[#656158]">
						<!-- eslint-disable-next-line svelte/no-at-html-tags -- content is sanitized with DOMPurify -->
						{@html renderMarkdown(command.description)}
					</div>
				</article>
			{/each}
		</div>
	{/if}
</div>

<style>
	:global(.prose) {
		color: #656158;
	}
	:global(.prose strong) {
		color: #24231f;
		font-weight: 600;
	}
	:global(.prose code) {
		color: #99391f;
		background-color: #ebe7de;
		padding: 0.125rem 0.375rem;
		border-radius: 0.25rem;
		font-size: 0.875em;
	}
	:global(.prose ul) {
		list-style-type: disc;
		padding-left: 1.5rem;
		margin-top: 0.5rem;
	}
	:global(.prose li) {
		margin-top: 0.25rem;
	}
	:global(.prose p) {
		margin-top: 0.5rem;
		margin-bottom: 0.5rem;
	}
	:global(.prose p:first-child) {
		margin-top: 0;
	}
</style>
