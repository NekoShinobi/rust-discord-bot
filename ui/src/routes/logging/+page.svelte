<script lang="ts">
	import { tick, untrack } from 'svelte';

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

	interface LogPage {
		logs: LogEntry[];
		count: number;
		next_before: number | null;
		end: number;
		generation: number;
		reset: boolean;
	}

	interface LogFile {
		id: string;
		day: string;
		size: number;
		current: boolean;
	}

	interface LogFilesResponse {
		files: LogFile[];
		retention_days: number;
		retention_mb: number;
	}

	interface Filters {
		file: string;
		q: string;
		level: string;
	}

	const PAGE_SIZE = 500;
	const MAX_LIVE_ENTRIES = 5000;
	const POLL_MS = 5000;

	const levels = [
		{ value: '', label: 'All levels' },
		{ value: 'debug', label: 'Debug and up' },
		{ value: 'info', label: 'Info and up' },
		{ value: 'warn', label: 'Warnings and errors' },
		{ value: 'error', label: 'Errors only' }
	];

	let files = $state<LogFile[]>([]);
	let retention = $state<{ days: number; mb: number } | null>(null);
	let selectedFile = $state('current');
	let filterText = $state('');
	let query = $state('');
	let level = $state('');
	let logs = $state<LogEntry[]>([]);
	let nextBefore = $state<number | null>(null);
	let olderFoundNothing = $state(false);
	let isLoading = $state(true);
	let isLoadingOlder = $state(false);
	let error = $state('');
	let autoRefresh = $state(true);
	let selectedLog = $state<LogEntry | null>(null);
	let selectedDisplayMessage = $state('');
	let copied = $state(false);
	let copyTimeout: ReturnType<typeof setTimeout> | undefined;
	let logViewport: HTMLDivElement | undefined = $state();

	// Where the loaded view ends in the file, for the live poll. A new view
	// bumps `view`, so answers to an older view's requests are dropped.
	let end = 0;
	let generation = 0;
	let view = 0;
	let activeFilters: Filters = { file: 'current', q: '', level: '' };

	let viewingArchive = $derived(selectedFile !== 'current');
	let isLive = $derived(!viewingArchive && autoRefresh);
	let isFiltered = $derived(query !== '' || level !== '');
	let fileOptions = $derived(
		files.some((file) => file.id === selectedFile)
			? files
			: [
					...files,
					{ id: selectedFile, day: selectedFile, size: 0, current: selectedFile === 'current' }
				]
	);
	let selectedIndex = $derived(fileOptions.findIndex((file) => file.id === selectedFile));
	let selectedDay = $derived(fileOptions[selectedIndex]?.day ?? '');

	function isFollowingLatest(): boolean {
		if (!logViewport) return true;
		const distanceFromBottom =
			logViewport.scrollHeight - logViewport.scrollTop - logViewport.clientHeight;
		return distanceFromBottom < 48;
	}

	async function scrollToLatest() {
		await tick();
		if (logViewport) logViewport.scrollTop = logViewport.scrollHeight;
	}

	async function errorFrom(response: Response): Promise<string> {
		try {
			const body = await response.json();
			if (typeof body?.error === 'string') return body.error;
		} catch {
			// Not JSON; fall back to the status below.
		}
		return `HTTP error: ${response.status}`;
	}

	async function fetchPage(filters: Filters, extra: Record<string, number>): Promise<LogPage> {
		const params: Record<string, string> = { file: filters.file };
		if (filters.q) params.q = filters.q;
		if (filters.level) params.level = filters.level;
		for (const [key, value] of Object.entries(extra)) params[key] = String(value);
		const response = await fetch(`/api/logs?${new URLSearchParams(params)}`);
		if (!response.ok) throw new Error(await errorFrom(response));
		return response.json();
	}

	async function loadFiles() {
		try {
			const response = await fetch('/api/logs/files');
			if (!response.ok) return;
			const data: LogFilesResponse = await response.json();
			files = data.files;
			retention = { days: data.retention_days, mb: data.retention_mb };
		} catch {
			// The day picker keeps the list it had.
		}
	}

	async function loadLatest(filters: Filters) {
		const id = ++view;
		activeFilters = filters;
		isLoading = true;
		error = '';
		olderFoundNothing = false;
		try {
			const page = await fetchPage(filters, { limit: PAGE_SIZE });
			if (id !== view) return;
			logs = page.logs;
			nextBefore = page.next_before;
			end = page.end;
			generation = page.generation;
			await scrollToLatest();
		} catch (e) {
			if (id !== view) return;
			logs = [];
			nextBefore = null;
			error = e instanceof Error ? e.message : 'Failed to fetch logs';
		} finally {
			if (id === view) isLoading = false;
		}
	}

	async function loadOlder() {
		if (nextBefore === null || isLoadingOlder) return;
		const id = view;
		isLoadingOlder = true;
		const heightBefore = logViewport?.scrollHeight ?? 0;
		try {
			const page = await fetchPage(activeFilters, { limit: PAGE_SIZE, before: nextBefore });
			if (id !== view) return;
			logs = [...page.logs, ...logs];
			nextBefore = page.next_before;
			olderFoundNothing = page.logs.length === 0 && page.next_before !== null;
			await tick();
			// Keep the entry that was on screen where it was.
			if (logViewport) logViewport.scrollTop += logViewport.scrollHeight - heightBefore;
		} catch (e) {
			if (id === view) error = e instanceof Error ? e.message : 'Failed to fetch older logs';
		} finally {
			isLoadingOlder = false;
		}
	}

	async function poll() {
		if (isLoading) return;
		const id = view;
		try {
			const page = await fetchPage(activeFilters, { after: end, generation });
			if (id !== view) return;
			error = '';
			if (page.reset) {
				// Midnight started a new file, or a burst outran the poll.
				loadFiles();
				await loadLatest(activeFilters);
				return;
			}
			end = page.end;
			generation = page.generation;
			if (page.logs.length === 0) return;
			const follow = isFollowingLatest();
			if (follow && logs.length + page.logs.length > MAX_LIVE_ENTRIES) {
				await loadLatest(activeFilters);
				return;
			}
			logs = [...logs, ...page.logs];
			if (follow) await scrollToLatest();
		} catch (e) {
			if (id === view) error = e instanceof Error ? e.message : 'Failed to fetch logs';
		}
	}

	// Typing settles for a moment before the search runs on the server.
	$effect(() => {
		const text = filterText.trim();
		const timer = setTimeout(() => (query = text), 300);
		return () => clearTimeout(timer);
	});

	// A new day, search or level starts a new view.
	$effect(() => {
		const filters: Filters = { file: selectedFile, q: query, level };
		untrack(() => loadLatest(filters));
	});

	$effect(() => {
		untrack(loadFiles);
		const timer = setInterval(loadFiles, 60_000);
		return () => clearInterval(timer);
	});

	$effect(() => {
		if (!isLive) return;
		untrack(poll);
		const timer = setInterval(poll, POLL_MS);
		return () => clearInterval(timer);
	});

	$effect(() => {
		return () => {
			if (copyTimeout) clearTimeout(copyTimeout);
		};
	});

	function toggleAutoRefresh() {
		autoRefresh = !autoRefresh;
	}

	function stepDay(offset: number) {
		const next = fileOptions[selectedIndex + offset];
		if (next) selectedFile = next.id;
	}

	function formatDay(day: string): string {
		const parsed = new Date(`${day}T00:00:00Z`);
		if (Number.isNaN(parsed.getTime())) return day;
		return parsed.toLocaleDateString(undefined, {
			weekday: 'short',
			day: 'numeric',
			month: 'short',
			year: 'numeric',
			timeZone: 'UTC'
		});
	}

	function formatSize(bytes: number): string {
		if (bytes < 1024) return `${bytes} B`;
		const kb = bytes / 1024;
		if (kb < 1024) return `${kb < 10 ? kb.toFixed(1) : Math.round(kb)} KB`;
		const mb = kb / 1024;
		return `${mb < 10 ? mb.toFixed(1) : Math.round(mb)} MB`;
	}

	function shortDay(day: string): string {
		const parsed = new Date(`${day}T00:00:00Z`);
		if (Number.isNaN(parsed.getTime())) return day;
		return parsed.toLocaleDateString(undefined, {
			weekday: 'short',
			day: 'numeric',
			month: 'short',
			timeZone: 'UTC'
		});
	}

	function fileLabel(file: LogFile): string {
		const size = file.size > 0 ? ` · ${formatSize(file.size)}` : '';
		if (!file.current) return `${shortDay(file.day)}${size}`;
		const today = new Date().toISOString().slice(0, 10);
		return file.day === today ? `Today${size}` : `${shortDay(file.day)} · current${size}`;
	}

	function retentionText(): string {
		if (!retention) return '';
		const age = retention.days > 0 ? `${retention.days} days` : 'every day';
		const size = retention.mb > 0 ? `, up to ${retention.mb} MB` : '';
		return ` · keeps ${age}${size}`;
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
</script>

<div class="page-shell">
	<header class="page-heading">
		<div>
			<p class="page-kicker">
				{viewingArchive ? `Archive / ${formatDay(selectedDay)}` : 'Runtime stream'} / {logs.length}
				entries loaded
			</p>
			<h1 class="page-title">Logging</h1>
			<p class="page-intro">
				A structured, filterable view into the bot process. Pick a day to read past logs, and select
				any record to inspect its full message and source details.
			</p>
		</div>
		{#if !viewingArchive}
			<button onclick={toggleAutoRefresh} class="button-secondary">
				<span class={autoRefresh ? 'status-dot' : 'size-2 rounded-full bg-[#9b968c]'}></span>
				{autoRefresh ? 'Live stream' : 'Stream paused'}
			</button>
		{/if}
	</header>

	<div class="surface min-w-0 overflow-hidden rounded-[0.8rem]">
		<div class="flex flex-col gap-2 border-b border-[#d8d2c5] p-3 lg:flex-row">
			<div class="relative min-w-0 flex-1">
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
					aria-label="Search the log"
					placeholder="Search messages, levels, targets, or source files"
					class="!pl-10"
				/>
			</div>
			<select bind:value={level} aria-label="Lowest level shown" class="lg:!w-52">
				{#each levels as option (option.value)}
					<option value={option.value}>{option.label}</option>
				{/each}
			</select>
			<div class="flex gap-2 lg:w-[22rem]">
				<button
					onclick={() => stepDay(1)}
					disabled={selectedIndex >= fileOptions.length - 1}
					class="button-secondary shrink-0 !px-3 disabled:opacity-40"
					aria-label="Previous day"
					title="Previous day"
				>
					<svg class="size-3.5" viewBox="0 0 16 16" fill="none" aria-hidden="true">
						<path d="M10 3.5 5.5 8l4.5 4.5" stroke="currentColor" stroke-width="1.5" />
					</svg>
				</button>
				<select bind:value={selectedFile} aria-label="Log day" class="min-w-0 flex-1">
					{#each fileOptions as file (file.id)}
						<option value={file.id}>{fileLabel(file)}</option>
					{/each}
				</select>
				<button
					onclick={() => stepDay(-1)}
					disabled={selectedIndex <= 0}
					class="button-secondary shrink-0 !px-3 disabled:opacity-40"
					aria-label="Next day"
					title="Next day"
				>
					<svg class="size-3.5" viewBox="0 0 16 16" fill="none" aria-hidden="true">
						<path d="m6 3.5 4.5 4.5L6 12.5" stroke="currentColor" stroke-width="1.5" />
					</svg>
				</button>
			</div>
		</div>

		{#if error}
			<div class="error-banner !m-3">
				<strong>Log unavailable.</strong><span>{error}</span>
			</div>
		{/if}

		<div
			bind:this={logViewport}
			role="log"
			aria-label="Bot runtime log"
			class="max-h-[calc(100dvh-20rem)] min-h-96 min-w-0 overflow-x-hidden overflow-y-auto bg-[#24231f] font-mono text-xs text-[#d7d1c6] sm:text-sm"
		>
			{#if nextBefore !== null && !(isLoading && logs.length === 0)}
				<div class="border-b border-white/[0.055] px-4 py-3 text-center sm:px-6">
					<button
						onclick={loadOlder}
						disabled={isLoadingOlder}
						class="text-[0.68rem] font-semibold tracking-[0.08em] text-[#df8d70] uppercase transition-colors duration-200 hover:text-[#f0b39b] disabled:opacity-50"
					>
						{isLoadingOlder ? 'Loading…' : 'Load older entries'}
					</button>
					{#if olderFoundNothing}
						<p class="mt-1 text-[0.62rem] text-[#8f897f]">
							Nothing matched in that stretch. Load again to search further back.
						</p>
					{/if}
				</div>
			{/if}
			{#if isLoading && logs.length === 0}
				<div class="space-y-5 p-6">
					{#each [0, 1, 2, 3, 4, 5, 6, 7] as index (index)}
						<div class="skeleton h-3 rounded-sm opacity-{100 - index * 8}"></div>
					{/each}
				</div>
			{:else if logs.length === 0}
				<div class="p-6 text-[#8f897f]">
					{isFiltered ? 'No entries match the current filter.' : 'Nothing logged in this file yet.'}
				</div>
			{:else}
				{#each logs as entry, index (index)}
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
								>
									JSON
								</span>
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
			<span class="meta-line">
				Showing {logs.length} entries{nextBefore !== null ? ' · older entries above' : ''}
			</span>
			<span class="meta-line">
				{viewingArchive ? 'Archived day' : isLive ? 'Live / poll 5s' : 'Paused'}{retentionText()}
			</span>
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
				<button onclick={copySelectedLog} class="button-secondary">
					{copied ? 'Copied' : 'Copy message'}
				</button>
				<button onclick={closeLog} class="button-primary">Close</button>
			</div>
		</div>
	</dialog>
{/if}
