<script lang="ts">
	import { page } from '$app/stores';
	import { resolve } from '$app/paths';

	const navItems = [
		{ name: 'Logs', href: '/logging', index: '01' },
		{ name: 'Commands', href: '/commands', index: '02' },
		{ name: 'Emojis', href: '/emojis', index: '03' },
		{ name: 'Tags', href: '/tags', index: '04' },
		{ name: 'Tickets', href: '/tickets', index: '05' },
		{ name: 'History', href: '/history', index: '06' },
		{ name: 'AYDY', href: '/aydy', index: '07' },
		{ name: 'Releases', href: '/releases', index: '08' },
		{ name: 'Rin', href: '/rin', index: '09' }
	] as const;

	function isActive(href: string) {
		return $page.url.pathname === href;
	}
</script>

<header class="relative z-30 border-b border-[#d8d2c5] bg-[#f1eee7]/88 backdrop-blur-xl">
	<div class="mx-auto flex h-[4.5rem] max-w-[96rem] items-center px-4 sm:px-6 lg:px-10">
		<a href={resolve('/')} class="group flex shrink-0 items-center gap-3" aria-label="RinBot home">
			<span
				class="grid size-9 place-items-center rounded-[0.35rem] bg-[#24231f] text-sm font-semibold text-[#f7f4ed] transition-transform duration-300 group-hover:-rotate-3 group-active:scale-95"
			>
				R
			</span>
			<span class="leading-none">
				<span class="block text-sm font-semibold tracking-[-0.02em]">RinBot</span>
				<span
					class="mt-1 block font-mono text-[0.58rem] tracking-[0.16em] text-[#8a857b] uppercase"
				>
					Control room
				</span>
			</span>
		</a>

		<nav class="ml-auto hidden h-full items-stretch lg:flex" aria-label="Main navigation">
			{#each navItems as item (item.href)}
				<a
					href={resolve(item.href)}
					aria-current={isActive(item.href) ? 'page' : undefined}
					class="group relative flex min-w-[5.6rem] items-center justify-center border-l border-[#d8d2c5] px-3 text-sm font-medium transition-colors duration-200 last:border-r {isActive(
						item.href
					)
						? 'bg-[#24231f] text-[#f7f4ed]'
						: 'text-[#656158] hover:bg-[#e7e2d8] hover:text-[#24231f]'}"
				>
					<span class="absolute top-2 left-2 font-mono text-[0.52rem] tracking-wide opacity-50">
						{item.index}
					</span>
					{item.name}
				</a>
			{/each}
		</nav>

		<details class="group ml-auto lg:hidden">
			<summary
				class="flex list-none items-center gap-2 rounded-[0.35rem] border border-[#bbb4a6] px-3 py-2 text-xs font-semibold [&::-webkit-details-marker]:hidden"
			>
				<span>Menu</span>
				<span
					class="relative block h-3 w-4 before:absolute before:top-0 before:left-0 before:h-px before:w-4 before:bg-current after:absolute after:bottom-0 after:left-0 after:h-px after:w-4 after:bg-current"
				></span>
			</summary>
			<nav
				class="absolute inset-x-4 top-[4rem] grid grid-cols-2 gap-px overflow-hidden rounded-[0.55rem] border border-[#c9c2b5] bg-[#c9c2b5] shadow-[0_24px_60px_-32px_rgba(54,43,30,.55)] sm:right-6 sm:left-auto sm:w-[24rem]"
				aria-label="Mobile navigation"
			>
				{#each navItems as item (item.href)}
					<a
						href={resolve(item.href)}
						class="flex items-center justify-between bg-[#f7f4ed] px-4 py-4 text-sm font-medium hover:bg-[#ebe6dc] {isActive(
							item.href
						)
							? 'text-[#c64f2c]'
							: ''}"
					>
						{item.name}<span class="font-mono text-[0.6rem] text-[#8a857b]">{item.index}</span>
					</a>
				{/each}
			</nav>
		</details>
	</div>
</header>
