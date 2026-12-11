<script lang="ts">
	import { SvelteSet } from 'svelte/reactivity';

	interface HistoryEntry {
		timestamp: string;
		user: string;
		user_id: string;
		command: string;
		full_invocation?: string;
		guild: string;
		channel: string;
		success: boolean;
		error?: string;
	}

	interface HistoryResponse {
		history: HistoryEntry[];
		count: number;
	}

	let history = $state<HistoryEntry[]>([]);
	let isLoading = $state(true);
	let error = $state('');
	let autoRefresh = $state(true);
	let intervalId: ReturnType<typeof setInterval> | undefined;
	let expandedEntries = new SvelteSet<string>();

	function toggleExpand(key: string) {
		if (expandedEntries.has(key)) {
			expandedEntries.delete(key);
		} else {
			expandedEntries.add(key);
		}
	}

	async function fetchHistory(showLoading = false) {
		if (showLoading) {
			isLoading = true;
		}
		error = '';
		try {
			const response = await fetch('/api/history');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			const data: HistoryResponse = await response.json();
			history = data.history;
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to fetch history';
			console.error('Error fetching history:', e);
		} finally {
			isLoading = false;
		}
	}

	function formatTimestamp(timestamp: string): string {
		try {
			const date = new Date(timestamp);
			return date.toLocaleString();
		} catch {
			return timestamp;
		}
	}

	function toggleAutoRefresh() {
		autoRefresh = !autoRefresh;
		if (autoRefresh) {
			intervalId = setInterval(fetchHistory, 5000);
		} else {
			if (intervalId) {
				clearInterval(intervalId);
				intervalId = undefined;
			}
		}
	}

	$effect(() => {
		fetchHistory(true);
		if (autoRefresh) {
			intervalId = setInterval(() => fetchHistory(false), 5000);
		}
		return () => {
			if (intervalId) clearInterval(intervalId);
		};
	});
</script>

<div class="page-shell">
	<header class="page-heading">
		<div>
			<p class="page-kicker">Execution ledger / {history.length} recent</p>
			<h1 class="page-title">History</h1>
			<p class="page-intro">
				Review who ran what, where it happened, and whether the command completed successfully.
			</p>
		</div>
		<button onclick={toggleAutoRefresh} class="button-secondary">
			<span class={autoRefresh ? 'status-dot' : 'size-2 rounded-full bg-[#9b968c]'}
			></span>{autoRefresh ? 'Auto-refresh on' : 'Auto-refresh off'}
		</button>
	</header>

	{#if error}
		<div class="error-banner"><strong>History unavailable.</strong><span>{error}</span></div>
	{/if}

	{#if isLoading}
		<div class="surface space-y-5 rounded-[0.8rem] p-6">
			{#each [0, 1, 2, 3, 4, 5] as index (index)}<div class="grid grid-cols-4 gap-6">
					<div class="skeleton h-3"></div>
					<div class="skeleton h-3"></div>
					<div class="skeleton h-3"></div>
					<div class="skeleton h-3"></div>
				</div>{/each}
		</div>
	{:else if history.length === 0}
		<div class="empty-state">
			<h2>No command history yet</h2>
			<p>Completed command runs will appear here automatically.</p>
		</div>
	{:else}
		<div class="surface overflow-hidden rounded-[0.8rem]">
			<div class="overflow-x-auto">
				<table class="w-full min-w-[56rem]">
					<thead class="border-b border-[#d8d2c5] bg-[#ebe7de]">
						<tr>
							<th
								class="px-6 py-3 text-left font-mono text-[0.62rem] font-semibold tracking-[0.12em] text-[#77736a] uppercase"
							>
								Timestamp
							</th>
							<th
								class="px-6 py-3 text-left font-mono text-[0.62rem] font-semibold tracking-[0.12em] text-[#77736a] uppercase"
							>
								User
							</th>
							<th
								class="px-6 py-3 text-left font-mono text-[0.62rem] font-semibold tracking-[0.12em] text-[#77736a] uppercase"
							>
								Command
							</th>
							<th
								class="px-6 py-3 text-left font-mono text-[0.62rem] font-semibold tracking-[0.12em] text-[#77736a] uppercase"
							>
								Guild
							</th>
							<th
								class="px-6 py-3 text-left font-mono text-[0.62rem] font-semibold tracking-[0.12em] text-[#77736a] uppercase"
							>
								Status
							</th>
						</tr>
					</thead>
					<tbody class="divide-y divide-[#ded8cc]">
						{#each history as entry (entry.timestamp + entry.user_id)}
							{@const entryKey = entry.timestamp + entry.user_id}
							{@const isExpanded = expandedEntries.has(entryKey)}
							<tr class="transition-colors hover:bg-white/60">
								<td class="px-6 py-4 font-mono text-xs whitespace-nowrap text-[#656158]">
									{formatTimestamp(entry.timestamp)}
								</td>
								<td class="px-6 py-4 text-sm whitespace-nowrap">
									<div class="font-medium text-[#24231f]">{entry.user}</div>
									<div class="font-mono text-[0.65rem] text-[#8a857b]">{entry.user_id}</div>
								</td>
								<td class="px-6 py-4 text-sm">
									<button
										onclick={() => toggleExpand(entryKey)}
										class="w-full text-left font-mono text-[#99391f] transition-colors hover:text-[#c64f2c]"
									>
										<div class="flex items-center gap-2">
											{#if entry.full_invocation && entry.full_invocation !== `/${entry.command}`}
												<svg
													class="h-3 w-3 flex-shrink-0 transform transition-transform {isExpanded
														? 'rotate-90'
														: ''}"
													viewBox="0 0 10 10"
													fill="currentColor"
												>
													<path d="M2,1 L8,5 L2,9 Z" />
												</svg>
											{/if}
											<span
												class={entry.full_invocation &&
												entry.full_invocation !== `/${entry.command}`
													? ''
													: 'ml-5'}
											>
												/{entry.command}
											</span>
										</div>
										{#if isExpanded && entry.full_invocation}
											<div
												class="mt-2 ml-5 rounded-[0.25rem] border border-[#d8d2c5] bg-[#ebe7de] px-2 py-1 text-xs text-[#656158]"
											>
												{entry.full_invocation}
											</div>
										{/if}
									</button>
								</td>
								<td class="px-6 py-4 text-sm whitespace-nowrap">
									<div class="text-[#24231f]">{entry.guild}</div>
									<div class="text-xs text-[#8a857b]">{entry.channel}</div>
								</td>
								<td class="px-6 py-4 whitespace-nowrap">
									<span
										class="inline-flex items-center gap-2 font-mono text-[0.65rem] font-medium {entry.success
											? 'text-[#38664f]'
											: 'text-[#b33a2f]'}"
									>
										<span class="size-1.5 rounded-full bg-current"></span>{entry.success
											? 'Success'
											: 'Failed'}
									</span>
								</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
		</div>

		<div class="meta-line mt-4 text-right">
			Showing {history.length} most recent command{history.length !== 1 ? 's' : ''}
		</div>
	{/if}
</div>
