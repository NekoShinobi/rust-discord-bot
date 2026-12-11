<script lang="ts">
	import './layout.css';
	import favicon from '$lib/assets/favicon.svg';
	import Header from '$lib/components/Header.svelte';
	import Footer from '$lib/components/Footer.svelte';
	let { children } = $props();
</script>

<svelte:head>
	<link rel="icon" href={favicon} />
	<title>RinBot control room</title>
	<meta name="description" content="Operate and inspect RinBot across Discord servers." />
	<meta name="theme-color" content="#f1eee7" />
</svelte:head>

<a class="skip-link" href="#main-content">Skip to content</a>
<div class="relative flex min-h-[100dvh] flex-col overflow-x-clip text-[#24231f]">
	<Header />
	<main
		id="main-content"
		class="relative flex-1 px-4 pt-10 pb-20 sm:px-6 sm:pt-14 lg:px-10 lg:pt-20 lg:pb-28"
	>
		{@render children()}
	</main>
	<Footer />
</div>
