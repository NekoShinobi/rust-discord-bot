<script lang="ts">
	import { onMount } from 'svelte';

	interface UserStatus {
		user_name: string;
		last_response: number;
		enrolled_at: number;
		death_count: number;
		last_alive_start: number;
		alive_days: number;
		is_dead: boolean;
	}

	interface AydyState {
		channel_key: string;
		channel_id: number;
		guild_id: number | null;
		message_id: number | null;
		last_sent: number;
		enrolled_users: Record<string, UserStatus>;
	}

	interface AydyResponse {
		aydy: AydyState[];
		count: number;
	}

	let aydyStates = $state<AydyState[]>([]);
	let isLoading = $state(true);
	let error = $state('');
	let expandedChannel = $state<string | null>(null);

	async function fetchAydy() {
		isLoading = true;
		error = '';
		try {
			const response = await fetch('/api/aydy');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			const data: AydyResponse = await response.json();
			aydyStates = data.aydy;
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to fetch AYDY data';
			console.error('Error fetching AYDY data:', e);
		} finally {
			isLoading = false;
		}
	}

	function toggleExpand(channelKey: string) {
		expandedChannel = expandedChannel === channelKey ? null : channelKey;
	}

	function formatTimestamp(timestamp: number): string {
		return new Date(timestamp * 1000).toLocaleString();
	}

	function getRelativeTime(timestamp: number): string {
		const now = Math.floor(Date.now() / 1000);
		const diff = now - timestamp;
		const hours = Math.floor(diff / 3600);
		const days = Math.floor(hours / 24);

		if (days > 0) {
			return `${days} day${days !== 1 ? 's' : ''} ago`;
		} else if (hours > 0) {
			return `${hours} hour${hours !== 1 ? 's' : ''} ago`;
		} else {
			const minutes = Math.floor(diff / 60);
			return `${minutes} minute${minutes !== 1 ? 's' : ''} ago`;
		}
	}

	function getNonResponders(state: AydyState, hours: number): Array<[string, UserStatus]> {
		const cutoff = Math.floor(Date.now() / 1000) - hours * 3600;
		return Object.entries(state.enrolled_users).filter(([, user]) => user.last_response < cutoff);
	}

	function getUserCount(state: AydyState): number {
		return Object.keys(state.enrolled_users).length;
	}

	function getSortedUsers(state: AydyState): Array<[string, UserStatus]> {
		return Object.entries(state.enrolled_users).sort((a, b) => {
			// Sort by alive_days descending (longest alive streaks first)
			return (b[1].alive_days || 0) - (a[1].alive_days || 0);
		});
	}

	onMount(() => {
		fetchAydy();
		// Auto-refresh every 60 seconds
		const interval = setInterval(fetchAydy, 60000);
		return () => clearInterval(interval);
	});
</script>

<div class="aydy-page page-shell">
	<header class="page-heading">
		<div>
			<p class="page-kicker">Response monitor / {aydyStates.length} channels</p>
			<h1 class="page-title max-w-[12ch]">Are you dead yet?</h1>
			<p class="page-intro">
				Track active check-ins, response streaks, and members who have passed the 48-hour threshold.
			</p>
		</div>
		<div class="border-l-2 border-[#c64f2c] pl-5">
			<div class="flex items-center gap-3 text-sm font-medium">
				<span class="status-dot"></span>Checks active
			</div>
			<p class="meta-line mt-2">Refresh interval / 60 seconds</p>
		</div>
	</header>

	{#if error}
		<div class="error-banner"><strong>AYDY data unavailable.</strong><span>{error}</span></div>
	{/if}

	{#if isLoading}
		<div class="space-y-px border-y border-[#d8d2c5] bg-[#d8d2c5]">
			{#each [0, 1, 2] as index (index)}<div class="bg-[#f7f4ed] p-7">
					<div class="skeleton h-5 w-52"></div>
					<div class="skeleton mt-5 h-3 w-2/3"></div>
				</div>{/each}
		</div>
	{:else if aydyStates.length === 0}
		<div class="empty-state">
			<h2>No active checks</h2>
			<p>Run <code>/aydy start</code> in a Discord channel to begin tracking responses.</p>
		</div>
	{:else}
		<div class="stagger-in space-y-3">
			{#each aydyStates as state (state.channel_key)}
				{@const nonResponders48h = getNonResponders(state, 48)}
				{@const userCount = getUserCount(state)}
				<article class="channel-panel surface overflow-hidden rounded-[0.7rem]">
					<button
						class="grid w-full grid-cols-[1fr_auto] items-center gap-5 p-5 text-left transition-colors hover:bg-white/50 sm:p-6"
						onclick={() => toggleExpand(state.channel_key)}
						aria-expanded={expandedChannel === state.channel_key}
					>
						<div class="flex-1">
							<div class="flex items-center gap-4">
								<div>
									<h2 class="text-lg font-semibold tracking-[-0.025em]">
										Channel <code class="text-[#99391f]">{state.channel_id}</code>
									</h2>
									{#if state.guild_id}
										<p class="meta-line mt-1">Guild / {state.guild_id}</p>
									{/if}
								</div>
							</div>
							<div class="mt-4 flex flex-wrap gap-x-6 gap-y-2 text-sm text-[#77736a]">
								<div>
									<span class="font-mono font-medium text-[#24231f]">{userCount}</span> enrolled
									user{userCount !== 1 ? 's' : ''}
								</div>
								<div>
									<span
										class="font-mono font-medium {nonResponders48h.length > 0
											? 'text-[#b33a2f]'
											: 'text-[#38664f]'}">{nonResponders48h.length}</span
									> outside 48h
								</div>
								<div>
									Last sent <span class="text-[#565249]">{getRelativeTime(state.last_sent)}</span>
								</div>
							</div>
						</div>
						<div class="text-[#77736a]">
							<svg
								class="h-6 w-6 transition-transform {expandedChannel === state.channel_key
									? 'rotate-180'
									: ''}"
								fill="none"
								stroke="currentColor"
								viewBox="0 0 24 24"
							>
								<path
									stroke-linecap="round"
									stroke-linejoin="round"
									stroke-width="2"
									d="M19 9l-7 7-7-7"
								></path>
							</svg>
						</div>
					</button>

					{#if expandedChannel === state.channel_key}
						<div class="border-t border-[#d8d2c5] bg-[#ebe7de]/45 p-5 sm:p-6">
							<div class="mb-6">
								<h3 class="page-kicker mb-4">Channel details</h3>
								<div class="grid gap-4 text-sm sm:grid-cols-2">
									<div>
										<span class="text-[#77736a]">Channel ID</span><code class="ml-2 text-[#99391f]"
											>{state.channel_id}</code
										>
									</div>
									{#if state.guild_id}
										<div>
											<span class="text-[#77736a]">Guild ID</span><code class="ml-2"
												>{state.guild_id}</code
											>
										</div>
									{/if}
									{#if state.message_id}
										<div>
											<span class="text-[#77736a]">Message ID</span><code class="ml-2"
												>{state.message_id}</code
											>
										</div>
									{/if}
									<div>
										<span class="text-[#77736a]">Last sent</span><span class="ml-2"
											>{formatTimestamp(state.last_sent)}</span
										>
									</div>
								</div>
							</div>

							{#if userCount > 0}
								<div class="mb-4">
									<h3 class="page-kicker mb-3">
										Enrolled Users ({userCount})
									</h3>
									<div class="overflow-x-auto">
										<table class="w-full min-w-[50rem] text-sm">
											<thead class="border-b border-[#cfc8bb] bg-[#ebe7de]">
												<tr>
													<th class="px-4 py-2 text-left font-medium text-gray-300">Username</th>
													<th class="px-4 py-2 text-left font-medium text-gray-300">Alive Streak</th
													>
													<th class="px-4 py-2 text-left font-medium text-gray-300">Deaths</th>
													<th class="px-4 py-2 text-left font-medium text-gray-300"
														>Last Response</th
													>
													<th class="px-4 py-2 text-left font-medium text-gray-300">Status</th>
												</tr>
											</thead>
											<tbody class="divide-y divide-[#d8d2c5]">
												{#each getSortedUsers(state) as [userId, user], index (userId)}
													{@const hoursSinceResponse = Math.floor(
														(Date.now() / 1000 - user.last_response) / 3600
													)}
													{@const isDead = user.is_dead ?? hoursSinceResponse >= 48}
													<tr
														class="transition-colors hover:bg-white/60 {isDead
															? 'bg-[#f3dfd8]/45'
															: ''}"
													>
														<td class="px-4 py-3">
															<div class="flex items-center gap-2">
																{#if index < 3 && !isDead}<span class="rank"
																		>{String(index + 1).padStart(2, '0')}</span
																	>{/if}
																<div>
																	<div class="font-medium">{user.user_name}</div>
																	<code class="text-xs text-[#99391f]">{userId}</code>
																</div>
															</div>
														</td>
														<td class="px-4 py-3">
															<div class="font-mono font-semibold">
																{user.alive_days?.toFixed(1) ?? '0.0'} days
															</div>
															<span class="text-xs text-[#8a857b]"
																>Since {formatTimestamp(user.last_alive_start)}</span
															>
														</td>
														<td class="px-4 py-3">
															{#if user.death_count > 0}
																<span
																	class="inline-flex items-center rounded-full border border-red-500/30 bg-red-500/20 px-2 py-1 text-sm font-medium text-red-400"
																>
																	{user.death_count} deaths
																</span>
															{:else}
																<span class="text-gray-500">—</span>
															{/if}
														</td>
														<td class="px-4 py-3 text-[#565249]">
															{formatTimestamp(user.last_response)}
															<span class="block text-xs text-gray-500"
																>{getRelativeTime(user.last_response)}</span
															>
														</td>
														<td class="px-4 py-3">
															{#if isDead}
																<span
																	class="inline-flex items-center rounded-full border border-red-500/30 bg-red-500/20 px-2 py-1 text-xs font-medium text-red-400"
																>
																	Outside 48h
																</span>
															{:else if hoursSinceResponse >= 24}
																<span
																	class="inline-flex items-center rounded-full border border-yellow-500/30 bg-yellow-500/20 px-2 py-1 text-xs font-medium text-yellow-400"
																>
																	{hoursSinceResponse}h ago
																</span>
															{:else}
																<span
																	class="inline-flex items-center rounded-full border border-green-500/30 bg-green-500/20 px-2 py-1 text-xs font-medium text-green-400"
																>
																	Active
																</span>
															{/if}
														</td>
													</tr>
												{/each}
											</tbody>
										</table>
									</div>
								</div>
							{:else}
								<div class="py-6 text-center text-gray-500">No enrolled users yet</div>
							{/if}
						</div>
					{/if}
				</article>
			{/each}
		</div>
	{/if}
</div>

<style>
	.channel-panel {
		animation: reveal 0.55s cubic-bezier(0.16, 1, 0.3, 1) both;
	}
	.rank {
		display: inline-grid;
		width: 1.8rem;
		height: 1.8rem;
		place-items: center;
		border: 1px solid var(--line);
		font: 600 0.58rem var(--font-family-mono);
		color: var(--accent);
	}
	th {
		padding: 0.65rem 1rem;
		text-align: left;
		font: 600 0.6rem var(--font-family-mono);
		letter-spacing: 0.08em;
		text-transform: uppercase;
		color: var(--muted);
	}
	code {
		font-family: var(--font-family-mono);
		font-size: 0.9em;
	}
	@media (max-width: 640px) {
		.aydy-page :global(.p-4) {
			padding-inline: 0.75rem;
		}
	}
</style>
