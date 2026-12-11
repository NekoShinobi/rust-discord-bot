<script lang="ts">
	import { onMount, tick } from 'svelte';

	type LogMessageType = 'text' | 'json';

	interface LogEntry {
		schema_version: number;
		timestamp: string;
		level: string;
		target: string;
		module_path: string | null;
		file: string | null;
		line: number | null;
		message_type: LogMessageType;
		message: string;
	}

	interface LogsResponse {
		logs: LogEntry[];
		count: number;
	}

	let logs = $state<LogEntry[]>([]);
	let filteredLogs = $state<LogEntry[]>([]);
	let filterText = $state('');
	let isLoading = $state(true);
	let error = $state('');
	let autoRefresh = $state(true);
	let selectedLog = $state<LogEntry | null>(null);
	let selectedDisplayMessage = $state('');
	let copied = $state(false);
	let intervalId: ReturnType<typeof setInterval> | undefined;
	let copyTimeout: ReturnType<typeof setTimeout> | undefined;
	let logViewport: HTMLDivElement;
	let isInitialLoad = true;

	function isFollowingLatest(): boolean {
		if (isInitialLoad || !logViewport) return true;
		const distanceFromBottom =
			logViewport.scrollHeight - logViewport.scrollTop - logViewport.clientHeight;
		return distanceFromBottom < 48;
	}

	async function scrollToLatest() {
		await tick();
		if (logViewport) logViewport.scrollTop = logViewport.scrollHeight;
	}

	async function fetchLogs() {
		const followLatest = isFollowingLatest();
		isLoading = true;
		error = '';
		try {
			const response = await fetch('/api/logs');
			if (!response.ok) {
				throw new Error(`HTTP error: ${response.status}`);
			}
			const data: LogsResponse = await response.json();
			logs = data.logs;
			handleFilter();
			if (followLatest) await scrollToLatest();
			isInitialLoad = false;
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to fetch logs';
			console.error('Error fetching logs:', e);
		} finally {
			isLoading = false;
		}
	}

	function searchableText(entry: LogEntry): string {
		return [
			entry.timestamp,
			entry.level,
			entry.target,
			entry.module_path,
			entry.file,
			entry.message
		]
			.filter(Boolean)
			.join(' ')
			.toLowerCase();
	}

	function handleFilter() {
		const query = filterText.trim().toLowerCase();
		filteredLogs = query ? logs.filter((entry) => searchableText(entry).includes(query)) : logs;
	}

	function toggleAutoRefresh() {
		autoRefresh = !autoRefresh;
		if (autoRefresh) {
			fetchLogs();
			intervalId = setInterval(fetchLogs, 5000);
		} else if (intervalId) {
			clearInterval(intervalId);
			intervalId = undefined;
		}
	}

	function levelClass(level: string): string {
		switch (level.toUpperCase()) {
			case 'ERROR':
				return 'text-[#e4998d]';
			case 'WARN':
				return 'text-[#d8b47a]';
			case 'DEBUG':
				return 'text-[#aebac5]';
			case 'TRACE':
				return 'text-[#77736a]';
			default:
				return 'text-[#a8c5b1]';
		}
	}

	function formatTimestamp(timestamp: string): string {
		if (!timestamp) return 'Legacy record';
		const parsed = new Date(timestamp);
		return Number.isNaN(parsed.getTime()) ? timestamp : parsed.toLocaleString();
	}

	function compactTimestamp(timestamp: string): string {
		if (!timestamp) return 'legacy';
		const parsed = new Date(timestamp);
		if (Number.isNaN(parsed.getTime())) return timestamp;
		return parsed.toLocaleTimeString([], { hour12: false });
	}

	function previewMessage(message: string): string {
		const compact = message.slice(0, 321).replace(/\s+/g, ' ').trim();
		return message.length > 320 ? `${compact.slice(0, 320)}…` : compact;
	}

	function displayMessage(entry: LogEntry): string {
		if (entry.message_type !== 'json') return entry.message;
		try {
			return JSON.stringify(JSON.parse(entry.message), null, 2);
		} catch {
			return entry.message;
		}
	}

	function openLog(entry: LogEntry) {
		selectedLog = entry;
		selectedDisplayMessage = displayMessage(entry);
		copied = false;
	}

	function closeLog() {
		selectedLog = null;
		selectedDisplayMessage = '';
		copied = false;
	}

	async function copySelectedLog() {
		if (!selectedLog) return;
		await navigator.clipboard.writeText(selectedDisplayMessage);
		copied = true;
		if (copyTimeout) clearTimeout(copyTimeout);
		copyTimeout = setTimeout(() => (copied = false), 1500);
	}

	onMount(() => {
		fetchLogs();
		intervalId = setInterval(fetchLogs, 5000);
		return () => {
			if (intervalId) clearInterval(intervalId);
			if (copyTimeout) clearTimeout(copyTimeout);
		};
	});
</script>

<div class="page-shell">
	<header class="page-heading">
		<div>
			<p class="page-kicker">Runtime stream / {logs.length} entries</p>
			<h1 class="page-title">Logging</h1>
			<p class="page-intro">
				A structured, filterable view into the bot process. Select any record to inspect its full
				message and source details.
			</p>
		</div>
		<button onclick={toggleAutoRefresh} class="button-secondary">
			<span class={autoRefresh ? 'status-dot' : 'size-2 rounded-full bg-[#9b968c]'}></span>
			{autoRefresh ? 'Live stream' : 'Stream paused'}
		</button>
	</header>

	<div class="surface min-w-0 overflow-hidden rounded-[0.8rem]">
		<div class="border-b border-[#d8d2c5] p-3">
			<div class="relative">
				<svg
					class="pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2 text-[#8a857b]"
					viewBox="0 0 24 24"
					fill="none"
					aria-hidden="true"
				>
					<circle cx="11" cy="11" r="6.5" stroke="currentColor" stroke-width="1.5" />
					<path d="m16 16 4 4" stroke="currentColor" stroke-width="1.5" />
				</svg>
				<input
					type="text"
					bind:value={filterText}
					oninput={handleFilter}
					placeholder="Filter messages, levels, targets, or source files"
					class="!pl-10"
				/>
			</div>
		</div>

		{#if error}
			<div class="error-banner !m-3">
				<strong>Log stream unavailable.</strong><span>{error}</span>
			</div>
		{/if}

		<div
			bind:this={logViewport}
			role="log"
			aria-label="Bot runtime log"
			class="max-h-[calc(100dvh-20rem)] min-h-96 min-w-0 overflow-x-hidden overflow-y-auto bg-[#24231f] font-mono text-xs text-[#d7d1c6] sm:text-sm"
		>
			{#if isLoading && logs.length === 0}
				<div class="space-y-5 p-6">
					{#each [0, 1, 2, 3, 4, 5, 6, 7] as index (index)}
						<div class="skeleton h-3 rounded-sm opacity-{100 - index * 8}"></div>
					{/each}
				</div>
			{:else if filteredLogs.length === 0}
				<div class="p-6 text-[#8f897f]">No entries match the current filter.</div>
			{:else}
				{#each filteredLogs as entry, index (index)}
					<button
						onclick={() => openLog(entry)}
						class="group block w-full min-w-0 border-b border-white/[0.055] px-4 py-3 text-left transition-colors duration-200 hover:bg-white/[0.055] active:bg-white/[0.08] sm:px-6"
					>
						<span class="flex min-w-0 items-center gap-3">
							<span class="w-[5.5rem] shrink-0 text-[0.62rem] text-[#8f897f] tabular-nums">
								{compactTimestamp(entry.timestamp)}
							</span>
							<span
								class="w-12 shrink-0 text-[0.6rem] font-semibold tracking-[0.08em] {levelClass(
									entry.level
								)}"
							>
								{entry.level}
							</span>
							<span class="hidden max-w-48 min-w-0 truncate text-[0.62rem] text-[#8f897f] sm:block">
								{entry.target}
							</span>
							<span class="min-w-0 flex-1 truncate text-[#d7d1c6]">
								{previewMessage(entry.message)}
							</span>
							{#if entry.message_type === 'json'}
								<span
									class="shrink-0 border border-[#c64f2c]/45 px-1.5 py-0.5 text-[0.52rem] font-semibold tracking-[0.09em] text-[#df8d70] uppercase"
									>JSON</span
								>
							{/if}
							<svg
								class="size-3.5 shrink-0 text-[#77736a] transition-transform duration-200 group-hover:translate-x-0.5"
								viewBox="0 0 16 16"
								fill="none"
								aria-hidden="true"
							>
								<path d="m6 3.5 4.5 4.5L6 12.5" stroke="currentColor" stroke-width="1.5" />
							</svg>
						</span>
					</button>
				{/each}
			{/if}
		</div>

		<div class="flex items-center justify-between border-t border-[#d8d2c5] px-4 py-3">
			<span class="meta-line">Showing {filteredLogs.length} / {logs.length} entries</span>
			<span class="meta-line">JSONL / poll 5s</span>
		</div>
	</div>
</div>

{#if selectedLog}
	<dialog
		open
		class="app-modal-overlay"
		onclick={(event) => {
			if (event.target === event.currentTarget) closeLog();
		}}
		onkeydown={(event) => {
			if (event.key === 'Escape') closeLog();
		}}
	>
		<div class="app-modal-panel app-modal-panel--wide" aria-labelledby="log-modal-title">
			<div class="app-modal-header">
				<div class="min-w-0">
					<p class="page-kicker mb-1">Log inspector</p>
					<h2 id="log-modal-title" class="app-modal-title truncate">{selectedLog.target}</h2>
				</div>
				<button onclick={closeLog} class="app-modal-close" aria-label="Close log inspector">
					<svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
						<path d="m3 3 10 10M13 3 3 13" stroke="currentColor" stroke-width="1.5" />
					</svg>
				</button>
			</div>

			<div class="app-modal-body">
				<div
					class="grid gap-px overflow-hidden rounded-[0.45rem] border border-[#d8d2c5] bg-[#d8d2c5] sm:grid-cols-2 lg:grid-cols-4"
				>
					<div class="bg-[#ebe7de] p-3">
						<p class="meta-line">Timestamp</p>
						<p class="mt-1 text-sm">{formatTimestamp(selectedLog.timestamp)}</p>
					</div>
					<div class="bg-[#ebe7de] p-3">
						<p class="meta-line">Level</p>
						<p class="mt-1 font-mono text-sm">{selectedLog.level}</p>
					</div>
					<div class="min-w-0 bg-[#ebe7de] p-3">
						<p class="meta-line">Module</p>
						<p class="mt-1 truncate font-mono text-xs">
							{selectedLog.module_path ?? selectedLog.target}
						</p>
					</div>
					<div class="min-w-0 bg-[#ebe7de] p-3">
						<p class="meta-line">Source</p>
						<p class="mt-1 truncate font-mono text-xs">
							{selectedLog.file
								? `${selectedLog.file}${selectedLog.line ? `:${selectedLog.line}` : ''}`
								: 'Unavailable'}
						</p>
					</div>
				</div>

				<div class="mt-6 flex items-center justify-between gap-4">
					<h3 class="text-sm font-semibold">
						{selectedLog.message_type === 'json' ? 'JSON payload' : 'Message'}
					</h3>
					<span class="meta-line">Schema v{selectedLog.schema_version}</span>
				</div>
				<pre
					class="mt-3 max-h-[58dvh] min-h-48 max-w-full overflow-auto overscroll-contain rounded-[0.5rem] bg-[#24231f] p-4 font-mono text-xs leading-6 text-[#e4ded2] {selectedLog.message_type ===
					'json'
						? 'whitespace-pre'
						: '[overflow-wrap:anywhere] break-words whitespace-pre-wrap'}">{selectedDisplayMessage}</pre>
			</div>

			<div class="app-modal-footer">
				<button onclick={copySelectedLog} class="button-secondary"
					>{copied ? 'Copied' : 'Copy message'}</button
				>
				<button onclick={closeLog} class="button-primary">Close</button>
			</div>
		</div>
	</dialog>
{/if}
