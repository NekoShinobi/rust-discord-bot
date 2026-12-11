<script lang="ts">
	import { onMount } from 'svelte';

	interface EmbedConfig {
		title?: string;
		description?: string;
		url?: string;
		color?: number;
		author_name?: string;
		author_url?: string;
		author_icon_url?: string;
		footer_text?: string;
		footer_icon_url?: string;
		image_url?: string;
		thumbnail_url?: string;
	}

	interface ButtonConfig {
		label: string;
		emoji?: string;
	}

	interface ModalField {
		label: string;
		placeholder?: string;
		style: 'Short' | 'Paragraph';
	}

	interface ModalConfig {
		title_field: ModalField;
		description_field: ModalField;
	}

	interface TicketMenu {
		id: string;
		channel_id: number;
		message_id?: number;
		guild_id: number;
		category_id: number;
		embed_config: EmbedConfig;
		button_config: ButtonConfig;
		modal_config: ModalConfig;
	}

	interface Channel {
		id: string;
		name: string;
		guild_id: string;
		guild_name: string;
	}

	interface Category {
		id: string;
		name: string;
		guild_id: string;
		guild_name: string;
	}

	interface ChannelsResponse {
		channels: Channel[];
		categories: Category[];
	}

	interface TicketsResponse {
		tickets: TicketMenu[];
		count: number;
	}

	let tickets = $state<TicketMenu[]>([]);
	let channels = $state<Channel[]>([]);
	let categories = $state<Category[]>([]);
	let isLoading = $state(true);
	let error = $state('');

	// Modal state
	let showModal = $state(false);
	let modalMode = $state<'create' | 'edit'>('create');

	// Form fields
	let formId = $state('');
	let formChannelId = $state('');
	let formGuildId = $state('');
	let formCategoryId = $state('');

	// Embed config
	let embedTitle = $state('Support tickets');
	let embedDescription = $state('Click the button below to create a support ticket.');
	let embedUrl = $state('');
	let embedColor = $state('#5865F2');
	let embedAuthorName = $state('');
	let embedAuthorUrl = $state('');
	let embedAuthorIcon = $state('');
	let embedFooterText = $state('');
	let embedFooterIcon = $state('');
	let embedImageUrl = $state('');
	let embedThumbnailUrl = $state('');

	// Button config
	let buttonLabel = $state('Create Ticket');
	let buttonEmoji = $state('');
	let modalError = $state('');
	let deleteError = $state('');

	// Modal config
	let modalTitleLabel = $state('Title');
	let modalTitlePlaceholder = $state('Brief description of your issue');
	let modalDescLabel = $state('Description');
	let modalDescPlaceholder = $state('Please provide details about your request');

	// Delete confirmation modal state
	let showDeleteModal = $state(false);
	let deleteIdPending = $state('');

	async function fetchTickets() {
		isLoading = true;
		error = '';
		try {
			const response = await fetch('/api/tickets');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			const data: TicketsResponse = await response.json();
			tickets = data.tickets;
		} catch (e) {
			error = e instanceof Error ? e.message : 'Failed to fetch tickets';
			console.error('Error fetching tickets:', e);
		} finally {
			isLoading = false;
		}
	}

	async function fetchChannels() {
		try {
			const response = await fetch('/api/channels');
			if (!response.ok) {
				throw new Error(`HTTP error! status: ${response.status}`);
			}
			const data: ChannelsResponse = await response.json();
			channels = data.channels;
			categories = data.categories;
		} catch (e) {
			console.error('Error fetching channels:', e);
		}
	}

	onMount(() => {
		fetchTickets();
		fetchChannels();
	});

	function openCreateModal() {
		modalMode = 'create';
		resetForm();
		modalError = '';
		showModal = true;
	}

	function openEditModal(ticket: TicketMenu) {
		modalMode = 'edit';
		loadTicketIntoForm(ticket);
		modalError = '';
		showModal = true;
	}

	function resetForm() {
		formId = '';
		formChannelId = '';
		formGuildId = '';
		formCategoryId = '';
		embedTitle = 'Support tickets';
		embedDescription = 'Click the button below to create a support ticket.';
		embedUrl = '';
		embedColor = '#5865F2';
		embedAuthorName = '';
		embedAuthorUrl = '';
		embedAuthorIcon = '';
		embedFooterText = '';
		embedFooterIcon = '';
		embedImageUrl = '';
		embedThumbnailUrl = '';
		buttonLabel = 'Create Ticket';
		buttonEmoji = '';
		modalTitleLabel = 'Title';
		modalTitlePlaceholder = 'Brief description of your issue';
		modalDescLabel = 'Description';
		modalDescPlaceholder = 'Please provide details about your request';
	}

	function loadTicketIntoForm(ticket: TicketMenu) {
		formId = ticket.id;
		formChannelId = ticket.channel_id.toString();
		formGuildId = ticket.guild_id.toString();
		formCategoryId = ticket.category_id.toString();
		embedTitle = ticket.embed_config.title || '';
		embedDescription = ticket.embed_config.description || '';
		embedUrl = ticket.embed_config.url || '';
		embedColor = ticket.embed_config.color
			? `#${ticket.embed_config.color.toString(16).padStart(6, '0')}`
			: '#5865F2';
		embedAuthorName = ticket.embed_config.author_name || '';
		embedAuthorUrl = ticket.embed_config.author_url || '';
		embedAuthorIcon = ticket.embed_config.author_icon_url || '';
		embedFooterText = ticket.embed_config.footer_text || '';
		embedFooterIcon = ticket.embed_config.footer_icon_url || '';
		embedImageUrl = ticket.embed_config.image_url || '';
		embedThumbnailUrl = ticket.embed_config.thumbnail_url || '';
		buttonLabel = ticket.button_config.label;
		buttonEmoji = ticket.button_config.emoji || '';
		modalTitleLabel = ticket.modal_config.title_field.label;
		modalTitlePlaceholder = ticket.modal_config.title_field.placeholder || '';
		modalDescLabel = ticket.modal_config.description_field.label;
		modalDescPlaceholder = ticket.modal_config.description_field.placeholder || '';
	}

	function closeModal() {
		showModal = false;
	}

	async function saveTicket() {
		if (!formId.trim() || !formChannelId || !formGuildId || !formCategoryId) {
			modalError = 'Menu ID, channel, guild, and category are required.';
			return;
		}
		modalError = '';

		const colorNum = parseInt(embedColor.replace('#', ''), 16);

		const ticketData = {
			id: formId,
			channel_id: formChannelId,
			guild_id: formGuildId,
			category_id: formCategoryId,
			embed_config: {
				title: embedTitle || null,
				description: embedDescription || null,
				url: embedUrl || null,
				color: colorNum || null,
				author_name: embedAuthorName || null,
				author_url: embedAuthorUrl || null,
				author_icon_url: embedAuthorIcon || null,
				footer_text: embedFooterText || null,
				footer_icon_url: embedFooterIcon || null,
				image_url: embedImageUrl || null,
				thumbnail_url: embedThumbnailUrl || null
			},
			button_config: {
				label: buttonLabel,
				emoji: buttonEmoji || null
			},
			modal_config: {
				title_field: {
					label: modalTitleLabel,
					placeholder: modalTitlePlaceholder || null,
					style: 'Short'
				},
				description_field: {
					label: modalDescLabel,
					placeholder: modalDescPlaceholder || null,
					style: 'Paragraph'
				}
			}
		};

		try {
			let response;
			if (modalMode === 'create') {
				response = await fetch('/api/tickets', {
					method: 'POST',
					headers: { 'Content-Type': 'application/json' },
					body: JSON.stringify(ticketData)
				});
			} else {
				response = await fetch(`/api/tickets/${formId}`, {
					method: 'PUT',
					headers: { 'Content-Type': 'application/json' },
					body: JSON.stringify(ticketData)
				});
			}

			if (!response.ok) {
				const errorData = await response.json();
				throw new Error(errorData.error || 'Failed to save ticket');
			}

			await fetchTickets();
			closeModal();
		} catch (e) {
			modalError = e instanceof Error ? e.message : 'Failed to save ticket';
		}
	}

	function confirmDelete(id: string) {
		deleteIdPending = id;
		deleteError = '';
		showDeleteModal = true;
	}

	async function deleteTicket() {
		try {
			const response = await fetch(`/api/tickets/${deleteIdPending}`, {
				method: 'DELETE'
			});

			if (!response.ok) {
				throw new Error('Failed to delete ticket');
			}

			await fetchTickets();
			showDeleteModal = false;
			deleteIdPending = '';
		} catch (e) {
			deleteError = e instanceof Error ? e.message : 'Failed to delete ticket';
		}
	}

	function getChannelName(channelId: number): string {
		const channel = channels.find((c) => c.id === channelId.toString());
		return channel ? `#${channel.name} (${channel.guild_name})` : `Channel ${channelId}`;
	}

	function getCategoryName(categoryId: number): string {
		const category = categories.find((c) => c.id === categoryId.toString());
		return category ? `${category.name} (${category.guild_name})` : `Category ${categoryId}`;
	}

	// When channel changes, auto-set guild
	$effect(() => {
		if (formChannelId) {
			const channel = channels.find((c) => c.id === formChannelId);
			if (channel) {
				formGuildId = channel.guild_id;
			}
		}
	});
</script>

<div class="ticket-page">
	<div class="header">
		<div>
			<p class="eyebrow">Workflow builder / {tickets.length} configured</p>
			<h1>Ticket menus</h1>
			<p class="intro">
				Configure the embeds, buttons, and intake fields that open support tickets inside Discord.
			</p>
		</div>
		<button onclick={openCreateModal} class="btn-primary"
			><span aria-hidden="true">+</span> New ticket menu</button
		>
	</div>

	{#if isLoading}
		<div class="loading"><span></span><span></span><span></span></div>
	{:else if error}
		<div class="error">{error}</div>
	{:else if tickets.length === 0}
		<div class="empty">
			<h2>No ticket menus yet</h2>
			<p>Create the first entry point for support requests.</p>
			<button onclick={openCreateModal} class="btn-primary">Create ticket menu</button>
		</div>
	{:else}
		<div class="tickets-grid">
			{#each tickets as ticket (ticket.id)}
				<div class="ticket-card">
					<div class="ticket-header">
						<h3>{ticket.id}</h3>
						<div class="ticket-actions">
							<button onclick={() => openEditModal(ticket)} class="btn-edit">Edit</button>
							<button onclick={() => confirmDelete(ticket.id)} class="btn-delete">Delete</button>
						</div>
					</div>
					<div class="ticket-info">
						<div class="info-row">
							<span class="label">Channel:</span>
							<span>{getChannelName(ticket.channel_id)}</span>
						</div>
						<div class="info-row">
							<span class="label">Category:</span>
							<span>{getCategoryName(ticket.category_id)}</span>
						</div>
						<div class="info-row">
							<span class="label">Button:</span>
							<span>{ticket.button_config.emoji} {ticket.button_config.label}</span>
						</div>
						{#if ticket.message_id}
							<div class="info-row">
								<span class="label">Message ID:</span>
								<span class="message-id">{ticket.message_id}</span>
							</div>
						{/if}
					</div>
				</div>
			{/each}
		</div>
	{/if}
</div>

<!-- Create/Edit Modal -->
{#if showModal}
	<dialog
		open
		class="app-modal-overlay modal-overlay"
		onclick={(event) => {
			if (event.target === event.currentTarget) closeModal();
		}}
	>
		<div class="app-modal-panel modal" aria-labelledby="ticket-modal-title">
			<div class="app-modal-header modal-header">
				<h2 id="ticket-modal-title" class="app-modal-title">
					{modalMode === 'create' ? 'Create ticket menu' : 'Edit ticket menu'}
				</h2>
				<button
					onclick={closeModal}
					class="app-modal-close btn-close"
					aria-label="Close ticket editor"
					><svg viewBox="0 0 16 16" fill="none" aria-hidden="true"
						><path d="m3 3 10 10M13 3 3 13" stroke="currentColor" stroke-width="1.5" /></svg
					></button
				>
			</div>
			<div class="app-modal-body modal-body">
				{#if modalError}<div class="form-error">{modalError}</div>{/if}
				<div class="form-section">
					<h3>Basic settings</h3>
					<div class="form-group">
						<label for="id">Menu ID *</label>
						<input
							id="id"
							type="text"
							bind:value={formId}
							disabled={modalMode === 'edit'}
							placeholder="e.g., support-tickets"
						/>
					</div>
					<div class="form-group">
						<label for="channel">Channel *</label>
						<select id="channel" bind:value={formChannelId}>
							<option value="">Select a channel</option>
							{#each channels as channel (channel.id)}
								<option value={channel.id}>
									#{channel.name} ({channel.guild_name})
								</option>
							{/each}
						</select>
					</div>
					<div class="form-group">
						<label for="category">Category ID *</label>
						<input
							id="category"
							type="text"
							bind:value={formCategoryId}
							placeholder="Category ID (right-click category in Discord and Copy ID)"
						/>
					</div>
				</div>

				<div class="form-section">
					<h3>Embed configuration</h3>
					<div class="form-group">
						<label for="embed-title">Title</label>
						<input id="embed-title" type="text" bind:value={embedTitle} />
					</div>
					<div class="form-group">
						<label for="embed-desc">Description</label>
						<textarea id="embed-desc" bind:value={embedDescription} rows="3"></textarea>
					</div>
					<div class="form-row">
						<div class="form-group">
							<label for="embed-color">Color</label>
							<input id="embed-color" type="color" bind:value={embedColor} />
						</div>
						<div class="form-group">
							<label for="embed-url">URL</label>
							<input id="embed-url" type="text" bind:value={embedUrl} placeholder="https://..." />
						</div>
					</div>
					<div class="form-row">
						<div class="form-group">
							<label for="embed-image">Image URL</label>
							<input
								id="embed-image"
								type="text"
								bind:value={embedImageUrl}
								placeholder="https://..."
							/>
						</div>
						<div class="form-group">
							<label for="embed-thumb">Thumbnail URL</label>
							<input
								id="embed-thumb"
								type="text"
								bind:value={embedThumbnailUrl}
								placeholder="https://..."
							/>
						</div>
					</div>
					<details>
						<summary>Advanced embed options</summary>
						<div class="form-group">
							<label for="embed-author-name">Author Name</label>
							<input id="embed-author-name" type="text" bind:value={embedAuthorName} />
						</div>
						<div class="form-row">
							<div class="form-group">
								<label for="embed-author-url">Author URL</label>
								<input
									id="embed-author-url"
									type="text"
									bind:value={embedAuthorUrl}
									placeholder="https://..."
								/>
							</div>
							<div class="form-group">
								<label for="embed-author-icon">Author Icon URL</label>
								<input
									id="embed-author-icon"
									type="text"
									bind:value={embedAuthorIcon}
									placeholder="https://..."
								/>
							</div>
						</div>
						<div class="form-row">
							<div class="form-group">
								<label for="embed-footer-text">Footer Text</label>
								<input id="embed-footer-text" type="text" bind:value={embedFooterText} />
							</div>
							<div class="form-group">
								<label for="embed-footer-icon">Footer Icon URL</label>
								<input
									id="embed-footer-icon"
									type="text"
									bind:value={embedFooterIcon}
									placeholder="https://..."
								/>
							</div>
						</div>
					</details>
				</div>

				<div class="form-section">
					<h3>Button configuration</h3>
					<div class="form-row">
						<div class="form-group">
							<label for="button-label">Label *</label>
							<input id="button-label" type="text" bind:value={buttonLabel} />
						</div>
						<div class="form-group">
							<label for="button-emoji">Emoji</label>
							<input
								id="button-emoji"
								type="text"
								bind:value={buttonEmoji}
								placeholder="Optional custom emoji"
							/>
						</div>
					</div>
				</div>

				<div class="form-section">
					<h3>Modal configuration</h3>
					<div class="form-group">
						<label for="modal-title-label">Title Field Label *</label>
						<input id="modal-title-label" type="text" bind:value={modalTitleLabel} />
					</div>
					<div class="form-group">
						<label for="modal-title-placeholder">Title Field Placeholder</label>
						<input id="modal-title-placeholder" type="text" bind:value={modalTitlePlaceholder} />
					</div>
					<div class="form-group">
						<label for="modal-desc-label">Description Field Label *</label>
						<input id="modal-desc-label" type="text" bind:value={modalDescLabel} />
					</div>
					<div class="form-group">
						<label for="modal-desc-placeholder">Description Field Placeholder</label>
						<input id="modal-desc-placeholder" type="text" bind:value={modalDescPlaceholder} />
					</div>
				</div>
			</div>
			<div class="app-modal-footer modal-footer">
				<button onclick={closeModal} class="btn-secondary">Cancel</button>
				<button onclick={saveTicket} class="btn-primary">
					{modalMode === 'create' ? 'Create' : 'Update'}
				</button>
			</div>
		</div>
	</dialog>
{/if}

<!-- Delete Confirmation Modal -->
{#if showDeleteModal}
	<dialog
		open
		class="app-modal-overlay modal-overlay"
		onclick={(event) => {
			if (event.target === event.currentTarget) showDeleteModal = false;
		}}
	>
		<div
			class="app-modal-panel app-modal-panel--small modal modal-small"
			aria-labelledby="delete-ticket-title"
		>
			<div class="app-modal-header modal-header">
				<h2 id="delete-ticket-title" class="app-modal-title">Delete ticket menu?</h2>
			</div>
			<div class="app-modal-body modal-body">
				{#if deleteError}<div class="form-error">{deleteError}</div>{/if}
				<p>Ticket menu <strong>{deleteIdPending}</strong> will be removed permanently.</p>
			</div>
			<div class="app-modal-footer modal-footer">
				<button onclick={() => (showDeleteModal = false)} class="btn-secondary">Cancel</button>
				<button onclick={deleteTicket} class="btn-delete">Delete</button>
			</div>
		</div>
	</dialog>
{/if}

<style>
	.header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		margin-bottom: 2rem;
	}

	h1 {
		font-size: 2rem;
		font-weight: 700;
		color: #fff;
		margin: 0;
	}

	.loading,
	.error,
	.empty {
		text-align: center;
		padding: 3rem;
		color: #b9bbbe;
	}

	.error {
		color: #f04747;
	}

	.empty p {
		margin-bottom: 1rem;
		font-size: 1.1rem;
	}

	.tickets-grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(350px, 1fr));
		gap: 1.5rem;
	}

	.ticket-card {
		background: #2f3136;
		border-radius: 8px;
		padding: 1.5rem;
		border: 1px solid #202225;
	}

	.ticket-header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		margin-bottom: 1rem;
	}

	.ticket-header h3 {
		margin: 0;
		color: #fff;
		font-size: 1.25rem;
	}

	.ticket-actions {
		display: flex;
		gap: 0.5rem;
	}

	.ticket-info {
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
	}

	.info-row {
		display: flex;
		gap: 0.5rem;
		font-size: 0.9rem;
		color: #b9bbbe;
	}

	.info-row .label {
		font-weight: 600;
		color: #8e9297;
		min-width: 80px;
	}

	.message-id {
		font-family: 'Courier New', monospace;
		font-size: 0.85rem;
	}

	.btn-primary,
	.btn-secondary,
	.btn-edit,
	.btn-delete,
	.btn-close {
		padding: 0.5rem 1rem;
		border: none;
		border-radius: 4px;
		cursor: pointer;
		font-weight: 500;
		transition: all 0.2s;
	}

	.btn-primary {
		background: #5865f2;
		color: white;
	}

	.btn-primary:hover {
		background: #4752c4;
	}

	.btn-secondary {
		background: #4f545c;
		color: white;
	}

	.btn-secondary:hover {
		background: #5d6269;
	}

	.btn-edit {
		background: #3ba55d;
		color: white;
		padding: 0.4rem 0.8rem;
		font-size: 0.9rem;
	}

	.btn-edit:hover {
		background: #2d7d46;
	}

	.btn-delete {
		background: #ed4245;
		color: white;
		padding: 0.4rem 0.8rem;
		font-size: 0.9rem;
	}

	.btn-delete:hover {
		background: #c03537;
	}

	.btn-close {
		background: transparent;
		color: #b9bbbe;
		font-size: 1.5rem;
		padding: 0;
		width: 2rem;
		height: 2rem;
	}

	.btn-close:hover {
		color: #fff;
		background: #4f545c;
	}

	.modal-overlay {
		position: fixed;
		top: 0;
		left: 0;
		right: 0;
		bottom: 0;
		background: rgba(0, 0, 0, 0.85);
		display: flex;
		align-items: center;
		justify-content: center;
		z-index: 1000;
	}

	.modal {
		background: #36393f;
		border-radius: 8px;
		width: 90%;
		max-width: 700px;
		max-height: 90vh;
		overflow-y: auto;
	}

	.modal-small {
		max-width: 450px;
	}

	.modal-header {
		display: flex;
		justify-content: space-between;
		align-items: center;
		padding: 1.5rem;
		border-bottom: 1px solid #2f3136;
	}

	.modal-header h2 {
		margin: 0;
		color: #fff;
		font-size: 1.5rem;
	}

	.modal-body {
		padding: 1.5rem;
	}

	.modal-footer {
		display: flex;
		justify-content: flex-end;
		gap: 0.75rem;
		padding: 1.5rem;
		border-top: 1px solid #2f3136;
	}

	.form-section {
		margin-bottom: 2rem;
	}

	.form-section h3 {
		color: #fff;
		margin-top: 0;
		margin-bottom: 1rem;
		font-size: 1.1rem;
	}

	.form-group {
		margin-bottom: 1rem;
		flex: 1;
	}

	.form-row {
		display: flex;
		gap: 1rem;
	}

	label {
		display: block;
		margin-bottom: 0.5rem;
		color: #b9bbbe;
		font-weight: 500;
		font-size: 0.9rem;
	}

	input[type='text'],
	input[type='color'],
	select,
	textarea {
		width: 100%;
		padding: 0.75rem;
		background: #202225;
		border: 1px solid #2f3136;
		border-radius: 4px;
		color: #dcddde;
		font-size: 1rem;
		font-family: inherit;
	}

	input[type='color'] {
		height: 45px;
		cursor: pointer;
	}

	input:focus,
	select:focus,
	textarea:focus {
		outline: none;
		border-color: #5865f2;
	}

	input:disabled {
		opacity: 0.5;
		cursor: not-allowed;
	}

	details {
		margin-top: 1rem;
	}

	summary {
		color: #00aff4;
		cursor: pointer;
		user-select: none;
		margin-bottom: 1rem;
	}

	summary:hover {
		color: #00c9ff;
	}

	/* Operations-desk redesign overrides */
	.ticket-page {
		width: min(100%, 88rem);
		margin: 0 auto;
	}
	.header {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		gap: 2rem;
		align-items: end;
		margin-bottom: clamp(2rem, 5vw, 4rem);
	}
	.eyebrow {
		font: 600 0.7rem var(--font-family-mono);
		letter-spacing: 0.14em;
		text-transform: uppercase;
		color: var(--accent);
	}
	h1 {
		margin: 0.65rem 0 0;
		font-size: clamp(2.35rem, 6vw, 4.8rem);
		font-weight: 650;
		line-height: 0.92;
		letter-spacing: -0.055em;
		color: var(--ink);
	}
	.intro {
		max-width: 58ch;
		margin-top: 1rem;
		line-height: 1.65;
		color: var(--muted);
	}
	.loading,
	.error,
	.empty {
		padding: clamp(3rem, 8vw, 7rem) 1.5rem;
		text-align: center;
		border-block: 1px solid var(--line);
		color: var(--muted);
	}
	.loading {
		display: grid;
		gap: 1px;
		padding: 0;
		background: var(--line);
	}
	.loading span {
		height: 5rem;
		background: rgba(247, 244, 237, 0.85);
	}
	.empty h2 {
		font-size: 1.5rem;
		font-weight: 600;
		letter-spacing: -0.025em;
	}
	.empty p {
		margin: 0.6rem auto 1.5rem;
	}
	.error,
	.form-error {
		color: #812d24;
		background: #f3dfd8;
		border-left: 3px solid var(--danger);
	}
	.form-error {
		margin-bottom: 1.5rem;
		padding: 0.85rem 1rem;
		font-size: 0.9rem;
	}
	.tickets-grid {
		display: block;
		border-top: 1px solid var(--line);
	}
	.ticket-card {
		display: grid;
		grid-template-columns: minmax(12rem, 0.55fr) 1fr;
		gap: 2rem;
		padding: 1.5rem 0.5rem;
		background: transparent;
		border: 0;
		border-bottom: 1px solid var(--line);
		border-radius: 0;
		transition: background-color 0.25s ease;
	}
	.ticket-card:hover {
		background: rgba(247, 244, 237, 0.7);
	}
	.ticket-header {
		display: flex;
		flex-direction: column;
		align-items: flex-start;
		justify-content: space-between;
		gap: 1rem;
		margin: 0;
	}
	.ticket-header h3 {
		margin: 0;
		color: var(--ink);
		font-size: 1.25rem;
		font-weight: 600;
		letter-spacing: -0.025em;
	}
	.ticket-actions {
		display: flex;
		gap: 0.5rem;
	}
	.ticket-info {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 1rem 1.5rem;
	}
	.info-row {
		display: block;
		min-width: 0;
		font-size: 0.88rem;
		color: #565249;
	}
	.info-row .label {
		display: block;
		min-width: 0;
		margin-bottom: 0.25rem;
		font: 500 0.6rem var(--font-family-mono);
		letter-spacing: 0.1em;
		text-transform: uppercase;
		color: var(--muted);
	}
	.message-id {
		font-family: var(--font-family-mono);
		font-size: 0.8rem;
		overflow-wrap: anywhere;
	}
	.btn-primary,
	.btn-secondary,
	.btn-edit,
	.btn-delete,
	.btn-close {
		display: inline-flex;
		min-height: 2.7rem;
		align-items: center;
		justify-content: center;
		gap: 0.5rem;
		padding: 0.65rem 1rem;
		border: 1px solid transparent;
		border-radius: 0.38rem;
		font-size: 0.84rem;
		font-weight: 600;
		transition:
			transform 0.22s cubic-bezier(0.16, 1, 0.3, 1),
			background-color 0.22s ease,
			color 0.22s ease;
	}
	.btn-primary {
		color: #fffaf3;
		background: var(--accent);
	}
	.btn-primary:hover {
		background: var(--accent-dark);
		transform: translateY(-2px);
	}
	.btn-secondary,
	.btn-edit {
		color: var(--ink);
		background: transparent;
		border-color: #bdb6a9;
	}
	.btn-secondary:hover,
	.btn-edit:hover {
		background: var(--paper-deep);
		transform: translateY(-2px);
	}
	.btn-delete {
		color: var(--danger);
		background: transparent;
		border-color: rgba(179, 58, 47, 0.35);
	}
	.btn-delete:hover {
		color: white;
		background: var(--danger);
		transform: translateY(-2px);
	}
	.btn-edit,
	.btn-delete {
		min-height: 2.2rem;
		padding: 0.4rem 0.7rem;
		font-size: 0.76rem;
	}
	.btn-primary:active,
	.btn-secondary:active,
	.btn-edit:active,
	.btn-delete:active {
		transform: translateY(1px) scale(0.98);
	}
	.btn-close {
		width: 2.4rem;
		height: 2.4rem;
		min-height: 0;
		padding: 0;
		color: var(--muted);
		background: transparent;
	}
	.btn-close svg {
		width: 1rem;
	}
	.btn-close:hover {
		color: var(--ink);
		background: var(--paper-deep);
	}
	.modal-overlay {
		position: fixed;
		inset: 0;
		z-index: 50;
		display: flex;
		width: 100%;
		max-width: none;
		height: 100%;
		max-height: none;
		align-items: center;
		justify-content: center;
		margin: 0;
		padding: 1rem;
		background: rgba(36, 35, 31, 0.72);
		border: 0;
		backdrop-filter: blur(8px);
	}
	.modal {
		width: min(100%, 46rem);
		max-width: 46rem;
		max-height: 90dvh;
		overflow-y: auto;
		color: var(--ink);
		background: var(--paper);
		border: 1px solid var(--line);
		border-radius: 0.8rem;
		box-shadow: 0 30px 80px -40px rgba(20, 15, 10, 0.8);
	}
	.modal-small {
		max-width: 28rem;
	}
	.modal-header {
		position: sticky;
		top: 0;
		z-index: 1;
		display: flex;
		align-items: center;
		justify-content: space-between;
		padding: 1.25rem 1.5rem;
		background: rgba(247, 244, 237, 0.94);
		border-bottom: 1px solid var(--line);
		backdrop-filter: blur(12px);
	}
	.modal-header h2 {
		margin: 0;
		color: var(--ink);
		font-size: 1.4rem;
		font-weight: 600;
		letter-spacing: -0.03em;
	}
	.modal-body {
		padding: 1.5rem;
	}
	.modal-footer {
		position: sticky;
		bottom: 0;
		display: flex;
		justify-content: flex-end;
		gap: 0.75rem;
		padding: 1rem 1.5rem;
		background: rgba(247, 244, 237, 0.94);
		border-top: 1px solid var(--line);
		backdrop-filter: blur(12px);
	}
	.form-section {
		margin-bottom: 2.25rem;
		padding-top: 0.25rem;
	}
	.form-section + .form-section {
		padding-top: 1.5rem;
		border-top: 1px solid var(--line);
	}
	.form-section h3 {
		margin: 0 0 1.15rem;
		color: var(--ink);
		font-size: 1.05rem;
		font-weight: 600;
	}
	.form-group {
		flex: 1;
		margin-bottom: 1rem;
	}
	.form-row {
		display: flex;
		gap: 1rem;
	}
	label {
		display: block;
		margin-bottom: 0.45rem;
		color: var(--ink);
		font-size: 0.82rem;
		font-weight: 500;
	}
	input[type='text'],
	select,
	textarea {
		width: 100%;
		min-height: 2.85rem;
		padding: 0.68rem 0.85rem;
		color: var(--ink);
		background: rgba(255, 255, 255, 0.55);
		border: 1px solid var(--line);
		border-radius: 0.4rem;
	}
	input[type='color'] {
		width: 100%;
		height: 2.85rem;
		padding: 0.2rem;
		background: white;
		border: 1px solid var(--line);
		border-radius: 0.4rem;
	}
	input:focus,
	select:focus,
	textarea:focus {
		outline: none;
		border-color: var(--accent);
		box-shadow: 0 0 0 3px rgba(198, 79, 44, 0.12);
	}
	input:disabled {
		opacity: 0.55;
		cursor: not-allowed;
	}
	details {
		margin-top: 1rem;
		padding: 1rem;
		background: var(--paper-deep);
		border-radius: 0.45rem;
	}
	summary {
		margin: 0;
		color: var(--accent-dark);
		user-select: none;
	}
	details[open] summary {
		margin-bottom: 1rem;
	}
	@media (max-width: 767px) {
		.header {
			grid-template-columns: 1fr;
			align-items: start;
		}
		h1 {
			font-size: clamp(2.45rem, 14vw, 3.8rem);
		}
		.ticket-card {
			grid-template-columns: 1fr;
			padding-inline: 0;
		}
		.ticket-info {
			grid-template-columns: 1fr;
		}
		.form-row {
			flex-direction: column;
			gap: 0;
		}
	}
</style>
