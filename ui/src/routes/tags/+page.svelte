<script lang="ts">
	import { onMount } from 'svelte';

	interface Tag {
		key: string;
		value: string;
	}

	interface TagsResponse {
		tags: Tag[];
		count: number;
	}

	let tags = $state<Tag[]>([]);
	let filteredTags = $state<Tag[]>([]);
	let searchText = $state('');
	let expandedKey = $state<string | null>(null);
	let isLoading = $state(true);
	let error = $state('');

	// Modal state
	let showModal = $state(false);
	let modalMode = $state<'create' | 'edit'>('create');
	let modalKey = $state('');
	let modalValue = $state('');
	let originalKey = $state('');
	let modalError = $state('');

	// Delete confirmation modal state
	let showDeleteModal = $state(false);
	let deleteKeyPending = $state('');

	async function fetchTags() {
		isLoading = true;
		error = '';
		try {
			const response = await fetch('/api/tags');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			const data: TagsResponse = await response.json();
			tags = data.tags;
			filteredTags = data.tags;
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to fetch tags';
			console.error('Error fetching tags:', e);
		} finally {
			isLoading = false;
		}
	}

	function handleFilter() {
		if (!searchText.trim()) {
			filteredTags = tags;
		} else {
			const search = searchText.toLowerCase();
			filteredTags = tags.filter(
				(tag) => tag.key.toLowerCase().includes(search) || tag.value.toLowerCase().includes(search)
			);
		}
	}

	function toggleExpand(key: string) {
		expandedKey = expandedKey === key ? null : key;
	}

	function openCreateModal() {
		modalMode = 'create';
		modalKey = '';
		modalValue = '';
		originalKey = '';
		modalError = '';
		showModal = true;
	}

	function openEditModal(tag: Tag) {
		modalMode = 'edit';
		modalKey = tag.key;
		modalValue = tag.value;
		originalKey = tag.key;
		modalError = '';
		showModal = true;
	}

	function closeModal() {
		showModal = false;
		modalKey = '';
		modalValue = '';
		originalKey = '';
		modalError = '';
	}

	async function saveTag() {
		if (!modalKey.trim() || !modalValue.trim()) {
			modalError = 'Both key and value are required.';
			return;
		}
		modalError = '';

		try {
			let response;
			if (modalMode === 'create') {
				response = await fetch('/api/tags', {
					method: 'POST',
					headers: { 'Content-Type': 'application/json' },
					body: JSON.stringify({ key: modalKey, value: modalValue })
				});
			} else {
				response = await fetch(`/api/tags/${encodeURIComponent(originalKey)}`, {
					method: 'PUT',
					headers: { 'Content-Type': 'application/json' },
					body: JSON.stringify({ key: modalKey, value: modalValue })
				});
			}

			if (!response.ok) {
				const errorData = await response.json();
				throw new Error(errorData.error || 'Failed to save tag');
			}

			closeModal();
			await fetchTags();
		} catch (e) {
			modalError = e instanceof Error ? e.message : 'Failed to save tag';
		}
	}

	function openDeleteModal(key: string) {
		deleteKeyPending = key;
		showDeleteModal = true;
	}

	function closeDeleteModal() {
		showDeleteModal = false;
		deleteKeyPending = '';
	}

	async function confirmDelete() {
		try {
			const response = await fetch(`/api/tags/${encodeURIComponent(deleteKeyPending)}`, {
				method: 'DELETE'
			});

			if (!response.ok) {
				const errorData = await response.json();
				throw new Error(errorData.error || 'Failed to delete tag');
			}

			closeDeleteModal();
			await fetchTags();
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to delete tag';
			closeDeleteModal();
		}
	}

	onMount(() => {
		fetchTags();
	});

	$effect(() => {
		handleFilter();
	});
</script>

<div class="page-shell">
	<header class="page-heading">
		<div>
			<p class="page-kicker">Response library / {tags.length} saved</p>
			<h1 class="page-title">Tags</h1>
			<p class="page-intro">
				Maintain the reusable text snippets RinBot can retrieve inside Discord.
			</p>
		</div>
		<button onclick={openCreateModal} class="button-primary">
			<svg class="size-4" viewBox="0 0 24 24" fill="none" aria-hidden="true"
				><path d="M12 5v14M5 12h14" stroke="currentColor" stroke-width="1.5" /></svg
			>New tag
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
			<input
				type="text"
				bind:value={searchText}
				placeholder="Search keys and values"
				class="!pl-10"
			/>
		</div>
	</div>
	<p class="meta-line mb-8">Showing {filteredTags.length} of {tags.length} tags</p>

	{#if error}
		<div class="error-banner"><strong>Tag library unavailable.</strong><span>{error}</span></div>
	{/if}

	{#if isLoading}
		<div class="space-y-px border-y border-[#d8d2c5] bg-[#d8d2c5]">
			{#each [0, 1, 2, 3, 4, 5] as index (index)}<div class="bg-[#f7f4ed] p-6">
					<div class="skeleton h-4 w-40"></div>
				</div>{/each}
		</div>
	{:else if filteredTags.length === 0}
		<div class="empty-state">
			<h2>No matching tags</h2>
			<p>Try a different search, or create a new reusable response.</p>
		</div>
	{:else}
		<div class="stagger-in divide-y divide-[#d8d2c5] border-y border-[#d8d2c5]">
			{#each filteredTags as tag, index (tag.key)}
				<article style="--index: {index}" class="transition-colors hover:bg-[#f7f4ed]/70">
					<button
						onclick={() => toggleExpand(tag.key)}
						class="grid w-full grid-cols-[2.5rem_1fr_auto] items-center gap-4 px-2 py-5 text-left sm:px-4"
						aria-expanded={expandedKey === tag.key}
					>
						<span class="font-mono text-[0.62rem] text-[#9b968c]"
							>{String(index + 1).padStart(2, '0')}</span
						>
						<div class="min-w-0">
							<span class="block font-semibold tracking-[-0.02em]">{tag.key}</span>
							{#if expandedKey !== tag.key}<span class="mt-1 block truncate text-sm text-[#77736a]"
									>{tag.value.slice(0, 120)}{tag.value.length > 120 ? '…' : ''}</span
								>{/if}
						</div>
						<svg
							class="size-4 transform text-[#77736a] transition-transform {expandedKey === tag.key
								? 'rotate-90'
								: ''}"
							viewBox="0 0 16 16"
							fill="none"
						>
							<path d="m6 3.5 4.5 4.5L6 12.5" stroke="currentColor" stroke-width="1.5" />
						</svg>
					</button>

					{#if expandedKey === tag.key}
						<div class="border-t border-[#ded8cc] bg-[#f7f4ed] px-4 pb-5 sm:pr-5 sm:pl-[4.75rem]">
							<pre
								class="my-5 border-l-2 border-[#c64f2c] pl-4 font-mono text-sm leading-6 break-words whitespace-pre-wrap text-[#565249]">{tag.value}</pre>
							<div class="flex gap-2">
								<button onclick={() => openEditModal(tag)} class="button-secondary"> Edit </button>
								<button onclick={() => openDeleteModal(tag.key)} class="button-danger">
									Delete
								</button>
							</div>
						</div>
					{/if}
				</article>
			{/each}
		</div>
	{/if}
</div>

<!-- Modal -->
{#if showModal}
	<dialog
		open
		class="app-modal-overlay"
		onclick={(event) => {
			if (event.target === event.currentTarget) closeModal();
		}}
	>
		<div class="app-modal-panel" aria-labelledby="tag-modal-title">
			<div class="app-modal-header">
				<h2 id="tag-modal-title" class="app-modal-title">
					{modalMode === 'create' ? 'Create tag' : 'Edit tag'}
				</h2>
				<button onclick={closeModal} class="app-modal-close" aria-label="Close tag editor">
					<svg class="size-4" viewBox="0 0 16 16" fill="none" aria-hidden="true"
						><path d="m3 3 10 10M13 3 3 13" stroke="currentColor" stroke-width="1.5" /></svg
					>
				</button>
			</div>

			<div class="app-modal-body space-y-5">
				{#if modalError}<div class="error-banner !mb-0"><span>{modalError}</span></div>{/if}
				<div>
					<label for="tag-key" class="mb-2 block text-sm font-medium"> Key </label>
					<input
						id="tag-key"
						type="text"
						bind:value={modalKey}
						placeholder="for example, server-rules"
					/>
				</div>

				<div>
					<label for="tag-value" class="mb-2 block text-sm font-medium"> Value </label>
					<textarea
						id="tag-value"
						bind:value={modalValue}
						placeholder="Write the response RinBot should return"
						rows="8"
						class="resize-none"
					></textarea>
				</div>
			</div>

			<div class="app-modal-footer">
				<button onclick={closeModal} class="button-secondary"> Cancel </button>
				<button onclick={saveTag} class="button-primary">
					{modalMode === 'create' ? 'Create' : 'Save'}
				</button>
			</div>
		</div>
	</dialog>
{/if}

<!-- Delete Confirmation Modal -->
{#if showDeleteModal}
	<dialog
		open
		class="app-modal-overlay"
		onclick={(event) => {
			if (event.target === event.currentTarget) closeDeleteModal();
		}}
	>
		<div class="app-modal-panel app-modal-panel--small" aria-labelledby="delete-tag-title">
			<div class="app-modal-header">
				<h2 id="delete-tag-title" class="app-modal-title">Delete tag?</h2>
			</div>

			<div class="app-modal-body">
				<p class="text-[#656158]">
					The tag <strong class="text-[#24231f]">“{deleteKeyPending}”</strong> will be removed permanently.
				</p>
			</div>

			<div class="app-modal-footer">
				<button onclick={closeDeleteModal} class="button-secondary"> Cancel </button>
				<button onclick={confirmDelete} class="button-danger"> Delete </button>
			</div>
		</div>
	</dialog>
{/if}
