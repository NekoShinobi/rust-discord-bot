<script lang="ts">
	interface PersonaResponse {
		persona: string;
		custom: boolean;
		updated_at: string | null;
		default: string;
		max_chars: number;
	}

	interface Memory {
		id: string;
		title: string;
		content: string;
		source: string;
		created_at: string;
		updated_at: string;
	}

	interface MemoriesResponse {
		memories: Memory[];
		count: number;
	}

	// Persona
	let persona = $state<PersonaResponse | null>(null);
	let draft = $state('');
	let personaLoading = $state(true);
	let personaSaving = $state(false);
	let personaError = $state('');
	let personaNotice = $state('');
	let showResetModal = $state(false);

	const draftChars = $derived([...draft.trim()].length);
	const maxChars = $derived(persona?.max_chars ?? 8000);
	const isDirty = $derived(persona !== null && draft.trim() !== persona.persona.trim());
	const canSave = $derived(isDirty && !personaSaving && draftChars > 0 && draftChars <= maxChars);

	// Memories
	let memories = $state<Memory[]>([]);
	let memoriesLoading = $state(true);
	let memoriesError = $state('');
	let searchText = $state('');

	const filteredMemories = $derived.by(() => {
		const search = searchText.trim().toLowerCase();
		const newestFirst = [...memories].sort((a, b) => b.updated_at.localeCompare(a.updated_at));
		if (!search) return newestFirst;
		return newestFirst.filter(
			(m) => m.title.toLowerCase().includes(search) || m.content.toLowerCase().includes(search)
		);
	});

	let showMemoryModal = $state(false);
	let memoryModalMode = $state<'create' | 'edit'>('create');
	let memoryModalId = $state('');
	let memoryModalTitle = $state('');
	let memoryModalContent = $state('');
	let memoryModalError = $state('');
	let deletePending = $state<Memory | null>(null);

	async function errorFrom(response: Response, fallback: string): Promise<string> {
		try {
			const body = await response.json();
			return body.error || fallback;
		} catch {
			return fallback;
		}
	}

	async function fetchPersona(): Promise<PersonaResponse> {
		const response = await fetch('/api/ai/persona');
		if (!response.ok) throw new Error(await errorFrom(response, 'Failed to load the persona'));
		return response.json();
	}

	async function fetchMemories(): Promise<Memory[]> {
		const response = await fetch('/api/ai/memories');
		if (!response.ok) throw new Error(await errorFrom(response, 'Failed to load memories'));
		const data: MemoriesResponse = await response.json();
		return data.memories;
	}

	$effect(() => {
		let cancelled = false;
		(async () => {
			try {
				const loaded = await fetchPersona();
				if (cancelled) return;
				persona = loaded;
				draft = loaded.persona;
			} catch (e) {
				if (!cancelled)
					personaError = e instanceof Error ? e.message : 'Failed to load the persona';
			} finally {
				if (!cancelled) personaLoading = false;
			}
		})();
		(async () => {
			try {
				const loaded = await fetchMemories();
				if (!cancelled) memories = loaded;
			} catch (e) {
				if (!cancelled) memoriesError = e instanceof Error ? e.message : 'Failed to load memories';
			} finally {
				if (!cancelled) memoriesLoading = false;
			}
		})();
		return () => {
			cancelled = true;
		};
	});

	function formatDate(iso: string | null): string {
		if (!iso) return '';
		const date = new Date(iso);
		return Number.isNaN(date.getTime()) ? iso : date.toLocaleString();
	}

	async function savePersona() {
		if (!canSave) return;
		personaSaving = true;
		personaError = '';
		personaNotice = '';
		try {
			const response = await fetch('/api/ai/persona', {
				method: 'PUT',
				headers: { 'Content-Type': 'application/json' },
				body: JSON.stringify({ persona: draft })
			});
			if (!response.ok) throw new Error(await errorFrom(response, 'Failed to save the persona'));
			persona = await response.json();
			draft = persona?.persona ?? draft;
			personaNotice = 'Saved. Rin uses it from the next reply.';
		} catch (e) {
			personaError = e instanceof Error ? e.message : 'Failed to save the persona';
		} finally {
			personaSaving = false;
		}
	}

	function discardChanges() {
		if (persona) draft = persona.persona;
		personaNotice = '';
	}

	async function resetPersona() {
		showResetModal = false;
		personaSaving = true;
		personaError = '';
		personaNotice = '';
		try {
			const response = await fetch('/api/ai/persona', { method: 'DELETE' });
			if (!response.ok) throw new Error(await errorFrom(response, 'Failed to reset the persona'));
			persona = await response.json();
			draft = persona?.persona ?? '';
			personaNotice = 'Back to the config.toml persona.';
		} catch (e) {
			personaError = e instanceof Error ? e.message : 'Failed to reset the persona';
		} finally {
			personaSaving = false;
		}
	}

	function openCreateMemory() {
		memoryModalMode = 'create';
		memoryModalId = '';
		memoryModalTitle = '';
		memoryModalContent = '';
		memoryModalError = '';
		showMemoryModal = true;
	}

	function openEditMemory(memory: Memory) {
		memoryModalMode = 'edit';
		memoryModalId = memory.id;
		memoryModalTitle = memory.title;
		memoryModalContent = memory.content;
		memoryModalError = '';
		showMemoryModal = true;
	}

	function closeMemoryModal() {
		showMemoryModal = false;
		memoryModalError = '';
	}

	async function saveMemory() {
		if (!memoryModalTitle.trim() || !memoryModalContent.trim()) {
			memoryModalError = 'Both a title and content are required.';
			return;
		}
		memoryModalError = '';
		try {
			const editing = memoryModalMode === 'edit';
			const response = await fetch(
				editing ? `/api/ai/memories/${encodeURIComponent(memoryModalId)}` : '/api/ai/memories',
				{
					method: editing ? 'PUT' : 'POST',
					headers: { 'Content-Type': 'application/json' },
					body: JSON.stringify({ title: memoryModalTitle, content: memoryModalContent })
				}
			);
			if (!response.ok) throw new Error(await errorFrom(response, 'Failed to save the memory'));
			closeMemoryModal();
			memories = await fetchMemories();
		} catch (e) {
			memoryModalError = e instanceof Error ? e.message : 'Failed to save the memory';
		}
	}

	async function confirmDeleteMemory() {
		const pending = deletePending;
		deletePending = null;
		if (!pending) return;
		try {
			const response = await fetch(`/api/ai/memories/${encodeURIComponent(pending.id)}`, {
				method: 'DELETE'
			});
			if (!response.ok) throw new Error(await errorFrom(response, 'Failed to delete the memory'));
			memories = await fetchMemories();
		} catch (e) {
			memoriesError = e instanceof Error ? e.message : 'Failed to delete the memory';
		}
	}
</script>

<div class="page-shell">
	<header class="page-heading">
		<div>
			<p class="page-kicker">Persona and memory</p>
			<h1 class="page-title">Rin</h1>
			<p class="page-intro">
				Change how Rin talks and what Rin remembers. Edits apply from the next reply, with no
				restart.
			</p>
		</div>
	</header>

	<section class="mb-16" aria-labelledby="persona-heading">
		<div class="mb-4 flex flex-wrap items-end justify-between gap-3">
			<div>
				<h2 id="persona-heading" class="text-xl font-semibold tracking-[-0.02em]">Persona</h2>
				<p class="meta-line mt-1">
					{#if personaLoading}
						Loading…
					{:else if persona?.custom}
						Custom persona, saved {formatDate(persona.updated_at)}
					{:else if persona}
						Using the default from config.toml
					{/if}
				</p>
			</div>
			<p
				class="font-mono text-xs {draftChars > maxChars ? 'text-[#b33a2f]' : 'text-[#8a857b]'}"
				aria-live="polite"
			>
				{draftChars} / {maxChars}
			</p>
		</div>

		{#if personaError}
			<div class="error-banner">
				<strong>Persona unavailable.</strong><span>{personaError}</span>
			</div>
		{/if}

		{#if personaLoading}
			<div class="surface rounded-[0.55rem] p-6"><div class="skeleton h-48 w-full"></div></div>
		{:else if persona}
			<label for="persona-text" class="sr-only">Persona</label>
			<textarea id="persona-text" bind:value={draft} rows="18" spellcheck="true"></textarea>

			<div class="mt-4 flex flex-wrap items-center gap-2">
				<button onclick={savePersona} class="button-primary" disabled={!canSave}>
					{personaSaving ? 'Saving…' : 'Save persona'}
				</button>
				<button onclick={discardChanges} class="button-secondary" disabled={!isDirty}>
					Discard changes
				</button>
				{#if persona.custom}
					<button onclick={() => (showResetModal = true)} class="button-danger">
						Reset to config default
					</button>
				{/if}
				{#if personaNotice}
					<p class="meta-line ml-1" aria-live="polite">{personaNotice}</p>
				{:else if isDirty}
					<p class="meta-line ml-1">Unsaved changes</p>
				{/if}
			</div>
		{/if}
	</section>

	<section aria-labelledby="memory-heading">
		<div class="mb-4 flex flex-wrap items-end justify-between gap-3">
			<div>
				<h2 id="memory-heading" class="text-xl font-semibold tracking-[-0.02em]">Memory</h2>
				<p class="meta-line mt-1">
					{memories.length} notes. Rin sees all of them in every reply and adds new ones on its own.
				</p>
			</div>
			<button onclick={openCreateMemory} class="button-primary">
				<svg class="size-4" viewBox="0 0 24 24" fill="none" aria-hidden="true">
					<path d="M12 5v14M5 12h14" stroke="currentColor" stroke-width="1.5" />
				</svg>New memory
			</button>
		</div>

		<div class="toolbar mb-6 !grid-cols-1">
			<input type="text" bind:value={searchText} placeholder="Search titles and content" />
		</div>

		{#if memoriesError}
			<div class="error-banner">
				<strong>Memory unavailable.</strong><span>{memoriesError}</span>
			</div>
		{/if}

		{#if memoriesLoading}
			<div class="space-y-px border-y border-[#d8d2c5] bg-[#d8d2c5]">
				{#each [0, 1, 2] as index (index)}<div class="bg-[#f7f4ed] p-6">
						<div class="skeleton h-4 w-48"></div>
					</div>{/each}
			</div>
		{:else if filteredMemories.length === 0}
			<div class="empty-state">
				<h2>{memories.length === 0 ? 'No memories yet' : 'No matching memories'}</h2>
				<p>
					{memories.length === 0
						? 'Rin saves notes worth keeping as it chats, or you can add one here.'
						: 'Try a different search.'}
				</p>
			</div>
		{:else}
			<div class="stagger-in divide-y divide-[#d8d2c5] border-y border-[#d8d2c5]">
				{#each filteredMemories as memory, index (memory.id)}
					<article
						style="--index: {index}"
						class="grid gap-3 px-2 py-5 sm:grid-cols-[1fr_auto] sm:px-4"
					>
						<div class="min-w-0">
							<h3 class="font-semibold tracking-[-0.02em]">{memory.title}</h3>
							<p class="mt-2 text-sm leading-6 break-words whitespace-pre-wrap text-[#565249]">
								{memory.content}
							</p>
							<p class="mt-2 font-mono text-[0.65rem] tracking-wide text-[#8a857b] uppercase">
								{memory.source === 'rin' ? 'Saved by Rin' : 'Added here'} · updated {formatDate(
									memory.updated_at
								)}
							</p>
						</div>
						<div class="flex items-start gap-2">
							<button onclick={() => openEditMemory(memory)} class="button-secondary">Edit</button>
							<button onclick={() => (deletePending = memory)} class="button-danger">Delete</button>
						</div>
					</article>
				{/each}
			</div>
		{/if}
	</section>
</div>

{#if showMemoryModal}
	<dialog
		open
		class="app-modal-overlay"
		onclick={(event) => {
			if (event.target === event.currentTarget) closeMemoryModal();
		}}
	>
		<div class="app-modal-panel" aria-labelledby="memory-modal-title">
			<div class="app-modal-header">
				<h2 id="memory-modal-title" class="app-modal-title">
					{memoryModalMode === 'create' ? 'New memory' : 'Edit memory'}
				</h2>
				<button onclick={closeMemoryModal} class="app-modal-close" aria-label="Close memory editor">
					<svg class="size-4" viewBox="0 0 16 16" fill="none" aria-hidden="true">
						<path d="m3 3 10 10M13 3 3 13" stroke="currentColor" stroke-width="1.5" />
					</svg>
				</button>
			</div>

			<div class="app-modal-body space-y-5">
				{#if memoryModalError}<div class="error-banner !mb-0">
						<span>{memoryModalError}</span>
					</div>{/if}
				<div>
					<label for="memory-title" class="mb-2 block text-sm font-medium">Title</label>
					<input
						id="memory-title"
						type="text"
						bind:value={memoryModalTitle}
						placeholder="for example, Movie night"
					/>
				</div>
				<div>
					<label for="memory-content" class="mb-2 block text-sm font-medium">Content</label>
					<textarea
						id="memory-content"
						bind:value={memoryModalContent}
						placeholder="What Rin should remember"
						rows="8"
						class="resize-none"></textarea>
				</div>
			</div>

			<div class="app-modal-footer">
				<button onclick={closeMemoryModal} class="button-secondary">Cancel</button>
				<button onclick={saveMemory} class="button-primary">
					{memoryModalMode === 'create' ? 'Create' : 'Save'}
				</button>
			</div>
		</div>
	</dialog>
{/if}

{#if deletePending}
	<dialog
		open
		class="app-modal-overlay"
		onclick={(event) => {
			if (event.target === event.currentTarget) deletePending = null;
		}}
	>
		<div class="app-modal-panel app-modal-panel--small" aria-labelledby="delete-memory-title">
			<div class="app-modal-header">
				<h2 id="delete-memory-title" class="app-modal-title">Delete memory?</h2>
			</div>
			<div class="app-modal-body">
				<p class="text-[#656158]">
					Rin will forget <strong class="text-[#24231f]">“{deletePending.title}”</strong>.
				</p>
			</div>
			<div class="app-modal-footer">
				<button onclick={() => (deletePending = null)} class="button-secondary">Cancel</button>
				<button onclick={confirmDeleteMemory} class="button-danger">Delete</button>
			</div>
		</div>
	</dialog>
{/if}

{#if showResetModal}
	<dialog
		open
		class="app-modal-overlay"
		onclick={(event) => {
			if (event.target === event.currentTarget) showResetModal = false;
		}}
	>
		<div class="app-modal-panel app-modal-panel--small" aria-labelledby="reset-persona-title">
			<div class="app-modal-header">
				<h2 id="reset-persona-title" class="app-modal-title">Reset the persona?</h2>
			</div>
			<div class="app-modal-body">
				<p class="text-[#656158]">
					The saved persona is discarded and Rin goes back to the one in config.toml.
				</p>
			</div>
			<div class="app-modal-footer">
				<button onclick={() => (showResetModal = false)} class="button-secondary">Cancel</button>
				<button onclick={resetPersona} class="button-danger">Reset</button>
			</div>
		</div>
	</dialog>
{/if}
