<script lang="ts">
	import { onMount } from 'svelte';
	import { readImage } from '@tauri-apps/plugin-clipboard-manager';
	import { dndzone, SHADOW_ITEM_MARKER_PROPERTY_NAME, type DndEvent } from 'svelte-dnd-action';
	import {
		ArrowLeft,
		Bot,
		Check,
		CircleAlert,
		ClipboardList,
		Code2,
		GitBranch,
		GitFork,
		GitMerge,
		Image as ImageIcon,
		Loader2,
		Play,
		RefreshCw,
		Send,
		Square,
		Upload
	} from 'lucide-svelte';
	import { api, onWorkflowLog } from '$lib/api';
	import {
		loadLinkedRepos,
		loadPlan,
		mergeIssueStatuses,
		saveLinkedRepo,
		savePlan,
		setIssueStatus
	} from '$lib/db';
	import {
		columns,
		type ClipboardIssueImage,
		type ColumnId,
		type EnvStatus,
		type Issue,
		type LinkedRepo,
		type RepoOption
	} from '$lib/types';

	let env = $state<EnvStatus | null>(null);
	let linkedRepos = $state<LinkedRepo[]>([]);
	let repoOptions = $state<RepoOption[]>([]);
	let activeRepo = $state<LinkedRepo | null>(null);
	let issues = $state<Issue[]>([]);
	let boardIssues = $state<Record<ColumnId, Issue[]>>(emptyBoardIssues());
	let selectedIssue = $state<Issue | null>(null);
	let ownerInput = $state('');
	let repoInput = $state('');
	let localPath = $state('');
	let selectedRepoName = $state('');
	let loading = $state('');
	let error = $state('');
	let logs = $state<{ runId: string; stream: string; line: string }[]>([]);
	let planMarkdown = $state('');
	let diffText = $state('');
	let checksText = $state('');
	let reviewJson = $state('');
	let feedbackText = $state('');
	let newIssueOpen = $state(false);
	let newIssueTitle = $state('');
	let newIssueBody = $state('');
	let newIssueImage = $state<(ClipboardIssueImage & { previewUrl: string }) | null>(null);

	let canRun = $derived(Boolean(env?.ghAvailable && env?.ghAuthenticated && env?.gitAvailable && env?.codexAvailable));
	let canLink = $derived(Boolean(env?.ghAvailable && env?.ghAuthenticated && env?.gitAvailable));
	let selectedPlanPr = $derived(selectedIssue?.prNumber);
	let selectedStatus = $derived(selectedIssue?.status);
	let canPlanSelected = $derived(selectedStatus === 'ready' && canRun && loading === '');
	let canImplementSelected = $derived(selectedStatus === 'plan-review' && Boolean(planMarkdown.trim()) && loading === '');
	let canPushSelected = $derived(
		selectedStatus === 'implementation' && Boolean(diffText.trim()) && Boolean(selectedIssue?.branch) && loading === ''
	);
	let canMarkReadySelected = $derived(selectedStatus === 'code-review' && Boolean(selectedPlanPr) && loading === '');
	let canMergeSelected = $derived(selectedStatus === 'code-review' && Boolean(selectedPlanPr) && loading === '');

	onMount(() => {
		let stopLogs = () => {};
		void onWorkflowLog((event) => {
			logs = [...logs.slice(-500), event];
		}).then((unlisten) => {
			stopLogs = unlisten;
		});
		void (async () => {
			await refreshEnvironment();
			linkedRepos = await loadLinkedRepos();
		})();
		return () => stopLogs();
	});

	async function refreshEnvironment() {
		await run('Checking local tools', async () => {
			env = await api.checkEnvironment();
		});
	}

	async function listRepos() {
		if (!ownerInput.trim()) return;
		await run('Loading repositories', async () => {
			repoOptions = await api.listRepos(ownerInput.trim());
			selectedRepoName = repoOptions[0] ? `${repoOptions[0].owner.login}/${repoOptions[0].name}` : '';
		});
	}

	async function linkRepo() {
		const ownerRepo = selectedRepoName || repoInput.trim();
		if (!ownerRepo) {
			error = 'Select a repository or type owner/name.';
			return;
		}
		if (!localPath.trim()) {
			error = 'Local checkout path is required. Enter the folder that contains this repo checkout.';
			return;
		}
		await run('Linking repository', async () => {
			const linked = await api.verifyRepoLink(ownerRepo, localPath.trim());
			await saveLinkedRepo(linked);
			linkedRepos = await loadLinkedRepos();
			repoInput = '';
			selectedRepoName = '';
			await openRepo(linked);
		});
	}

	async function openRepo(repo: LinkedRepo) {
		activeRepo = repo;
		localPath = repo.localPath;
		resetWorkspaceState();
		await refreshIssues();
	}

	function openNewIssue() {
		newIssueOpen = true;
		error = '';
	}

	function closeNewIssue() {
		newIssueOpen = false;
		newIssueTitle = '';
		newIssueBody = '';
		clearIssueImage();
	}

	function clearIssueImage() {
		if (newIssueImage?.previewUrl) {
			URL.revokeObjectURL(newIssueImage.previewUrl);
		}
		newIssueImage = null;
	}

	async function pasteIssueImage() {
		await run('Reading clipboard image', async () => {
			const clipboardImage = await readImage();
			const [rgba, size] = await Promise.all([clipboardImage.rgba(), clipboardImage.size()]);
			const previewUrl = await rgbaPreviewUrl(rgba, size.width, size.height);
			clearIssueImage();
			newIssueImage = {
				filename: `clipboard-image-${Date.now()}.png`,
				rgba: Array.from(rgba),
				width: size.width,
				height: size.height,
				previewUrl
			};
		});
	}

	async function rgbaPreviewUrl(rgba: Uint8Array, width: number, height: number) {
		const canvas = document.createElement('canvas');
		canvas.width = width;
		canvas.height = height;
		const context = canvas.getContext('2d');
		if (!context) throw new Error('Could not create image preview');
		context.putImageData(new ImageData(new Uint8ClampedArray(rgba), width, height), 0, 0);
		const blob = await new Promise<Blob>((resolve, reject) => {
			canvas.toBlob((value) => (value ? resolve(value) : reject(new Error('Could not encode preview'))), 'image/png');
		});
		return URL.createObjectURL(blob);
	}

	async function createIssueFromModal() {
		if (!activeRepo) return;
		const title = newIssueTitle.trim();
		if (!title) {
			error = 'Issue title is required.';
			return;
		}
		const image = newIssueImage
			? {
					filename: newIssueImage.filename,
					rgba: newIssueImage.rgba,
					width: newIssueImage.width,
					height: newIssueImage.height
				}
			: undefined;
		await run('Creating issue', async () => {
			const created = await api.createIssue({
				ownerRepo: activeRepo!.ownerRepo,
				title,
				body: newIssueBody,
				image
			});
			closeNewIssue();
			const loaded = await api.listIssues(activeRepo!.ownerRepo);
			setIssues(await mergeIssueStatuses(activeRepo!.ownerRepo, loaded));
			selectedIssue =
				issues.find((issue) => issue.number === created.number) ?? { ...created, status: 'backlog' };
			await hydrateSelectedIssue(selectedIssue);
		});
	}

	function returnToLauncher() {
		activeRepo = null;
		resetWorkspaceState();
	}

	function resetWorkspaceState() {
		setIssues([]);
		selectedIssue = null;
		planMarkdown = '';
		diffText = '';
		checksText = '';
		reviewJson = '';
		feedbackText = '';
	}

	async function refreshIssues() {
		if (!activeRepo) return;
		const repo = activeRepo;
		await run('Loading issues', async () => {
			const loaded = await api.listIssues(repo.ownerRepo);
			setIssues(await mergeIssueStatuses(repo.ownerRepo, loaded));
			selectedIssue = selectedIssue
				? issues.find((issue) => issue.number === selectedIssue?.number) ?? issues[0] ?? null
				: issues[0] ?? null;
			if (selectedIssue) await hydrateSelectedIssue(selectedIssue);
		});
	}

	async function selectIssue(issue: Issue) {
		selectedIssue = issue;
		await hydrateSelectedIssue(issue);
	}

	async function hydrateSelectedIssue(issue: Issue) {
		if (!activeRepo) return;
		const repo = activeRepo;
		await run('Loading issue detail', async () => {
			const detail = await api.viewIssue(repo.ownerRepo, issue.number);
			const cachedPlan = await loadPlan(repo.ownerRepo, issue.number);
			selectedIssue = { ...issue, ...detail, status: issue.status, prNumber: issue.prNumber, branch: issue.branch };
			planMarkdown = cachedPlan?.planMarkdown ?? '';
			diffText = '';
			checksText = '';
			reviewJson = '';
		});
	}

	async function moveIssue(issue: Issue, status: ColumnId) {
		if (!activeRepo) return;
		setIssues(issues.map((item) => (item.number === issue.number ? { ...item, status } : item)));
		await setIssueStatus(activeRepo.ownerRepo, issue.number, status, {
			prNumber: issue.prNumber,
			branch: issue.branch
		});
		if (selectedIssue?.number === issue.number) selectedIssue = { ...selectedIssue, status };
	}

	function emptyBoardIssues(): Record<ColumnId, Issue[]> {
		return columns.reduce(
			(acc, column) => {
				acc[column.id] = [];
				return acc;
			},
			{} as Record<ColumnId, Issue[]>
		);
	}

	function setIssues(nextIssues: Issue[]) {
		issues = nextIssues;
		boardIssues = groupIssuesByStatus(nextIssues);
	}

	function groupIssuesByStatus(source: Issue[]) {
		const grouped = emptyBoardIssues();
		for (const issue of source) {
			grouped[issue.status].push(issue);
		}
		return grouped;
	}

	function hasDndShadowMarker(issue: Issue) {
		return Boolean((issue as Issue & Record<string, unknown>)[SHADOW_ITEM_MARKER_PROPERTY_NAME]);
	}

	function visibleBoardCount(status: ColumnId) {
		return (boardIssues[status] ?? []).filter((issue) => !hasDndShadowMarker(issue)).length;
	}

	function boardKey(issue: Issue) {
		return `${issue.id}-${hasDndShadowMarker(issue) ? 'shadow' : 'item'}`;
	}

	function handleDndConsider(status: ColumnId, event: CustomEvent<DndEvent<Issue>>) {
		boardIssues = {
			...boardIssues,
			[status]: event.detail.items.map((issue) => ({ ...issue, status }))
		};
	}

	async function handleDndFinalize(status: ColumnId, event: CustomEvent<DndEvent<Issue>>) {
		if (!activeRepo) return;
		const repo = activeRepo;
		const updatedBoard = {
			...boardIssues,
			[status]: event.detail.items
				.filter((issue) => !hasDndShadowMarker(issue))
				.map((issue) => ({ ...issue, status }))
		};
		boardIssues = updatedBoard;

		const seen: string[] = [];
		const nextIssues: Issue[] = [];
		for (const column of columns) {
			for (const issue of updatedBoard[column.id] ?? []) {
				if (seen.includes(issue.id)) continue;
				seen.push(issue.id);
				nextIssues.push({ ...issue, status: column.id });
			}
		}
		setIssues(nextIssues);
		if (selectedIssue) {
			selectedIssue = nextIssues.find((issue) => issue.number === selectedIssue?.number) ?? selectedIssue;
		}
		await Promise.all(
			nextIssues.map((issue) =>
				setIssueStatus(repo.ownerRepo, issue.number, issue.status, {
					prNumber: issue.prNumber,
					branch: issue.branch
				})
			)
		);
	}

	async function createPlan() {
		if (!activeRepo || !selectedIssue) return;
		await moveIssue(selectedIssue, 'planning');
		await run('Creating issue plan', async () => {
			const result = await api.createPlan({
				ownerRepo: activeRepo!.ownerRepo,
				issueNumber: selectedIssue!.number,
				issueTitle: selectedIssue!.title,
				repoPath: activeRepo!.localPath,
				commentOnIssue: true
			});
			planMarkdown = result.planMarkdown;
			await savePlan(activeRepo!.ownerRepo, selectedIssue!.number, result.planMarkdown, {});
			setIssues(
				issues.map((issue) =>
					issue.number === selectedIssue?.number
						? { ...issue, status: 'plan-review', prNumber: undefined, branch: undefined }
						: issue
				)
			);
			selectedIssue = selectedIssue
				? { ...selectedIssue, status: 'plan-review', prNumber: undefined, branch: undefined }
				: selectedIssue;
			await setIssueStatus(activeRepo!.ownerRepo, selectedIssue!.number, 'plan-review', {
				clearMetadata: true
			});
		});
	}

	async function implementPlan() {
		if (!activeRepo || !selectedIssue || !planMarkdown.trim()) return;
		await moveIssue(selectedIssue, 'implementation');
		await run('Implementing approved plan', async () => {
			const result = await api.implementPlan({
				ownerRepo: activeRepo!.ownerRepo,
				issueNumber: selectedIssue!.number,
				issueTitle: selectedIssue!.title,
				repoPath: activeRepo!.localPath,
				baseBranch: activeRepo!.defaultBranch,
				planMarkdown
			});
			diffText = result.diff;
			checksText = result.checks;
			setIssues(
				issues.map((issue) =>
					issue.number === selectedIssue?.number ? { ...issue, branch: result.branch } : issue
				)
			);
			selectedIssue = selectedIssue ? { ...selectedIssue, branch: result.branch } : selectedIssue;
			await setIssueStatus(activeRepo!.ownerRepo, selectedIssue!.number, 'implementation', {
				branch: result.branch
			});
		});
	}

	async function commitAndPush() {
		if (!activeRepo || !selectedIssue?.branch) return;
		await run('Committing and pushing', async () => {
			const result = await api.commitAndPush({
				ownerRepo: activeRepo!.ownerRepo,
				repoPath: activeRepo!.localPath,
				issueNumber: selectedIssue!.number,
				issueTitle: selectedIssue!.title,
				branch: selectedIssue!.branch!,
				baseBranch: activeRepo!.defaultBranch
			});
			await setIssueStatus(activeRepo!.ownerRepo, selectedIssue!.number, 'code-review', {
				prNumber: result.prNumber,
				branch: selectedIssue!.branch
			});
			setIssues(
				issues.map((issue) =>
					issue.number === selectedIssue?.number
						? { ...issue, status: 'code-review', prNumber: result.prNumber, branch: selectedIssue!.branch }
						: issue
				)
			);
			selectedIssue = selectedIssue
				? { ...selectedIssue, status: 'code-review', prNumber: result.prNumber, branch: selectedIssue.branch }
				: selectedIssue;
		});
	}

	async function updatePrBody() {
		if (!activeRepo || !selectedIssue?.prNumber || !planMarkdown.trim()) return;
		await run('Updating PR body', async () => {
			await api.updatePrBody(activeRepo!.ownerRepo, selectedIssue!.prNumber!, activeRepo!.localPath, planMarkdown);
		});
	}

	async function loadReviews() {
		if (!activeRepo || !selectedIssue?.prNumber) return;
		await run('Loading PR review data', async () => {
			const data = await api.reviewThreads(activeRepo!.ownerRepo, selectedIssue!.prNumber!);
			reviewJson = JSON.stringify(data, null, 2);
		});
	}

	async function addressFeedback() {
		if (!activeRepo || !selectedIssue?.prNumber || !feedbackText.trim()) return;
		await run('Addressing feedback', async () => {
			const result = await api.addressFeedback({
				ownerRepo: activeRepo!.ownerRepo,
				prNumber: selectedIssue!.prNumber!,
				repoPath: activeRepo!.localPath,
				feedback: feedbackText
			});
			diffText = result.diff;
			checksText = result.checks;
		});
	}

	async function markReady() {
		if (!activeRepo || !selectedIssue?.prNumber) return;
		await run('Marking PR ready', async () => {
			await api.markReady(activeRepo!.ownerRepo, selectedIssue!.prNumber!);
		});
	}

	async function mergePr() {
		if (!activeRepo || !selectedIssue?.prNumber) return;
		await run('Merging PR', async () => {
			await api.mergePr(
				activeRepo!.ownerRepo,
				selectedIssue!.prNumber!,
				activeRepo!.localPath,
				activeRepo!.defaultBranch
			);
			setIssues(
				issues.map((issue) =>
					issue.number === selectedIssue?.number ? { ...issue, status: 'done' } : issue
				)
			);
			selectedIssue = selectedIssue ? { ...selectedIssue, status: 'done' } : selectedIssue;
			await setIssueStatus(activeRepo!.ownerRepo, selectedIssue!.number, 'done', {
				prNumber: selectedIssue!.prNumber,
				branch: selectedIssue!.branch
			});
		});
	}

	async function run(label: string, action: () => Promise<void>) {
		loading = label;
		error = '';
		try {
			await action();
		} catch (err) {
			error = err instanceof Error ? err.message : String(err);
		} finally {
			loading = '';
		}
	}

	function statusClass(status: EnvStatus | null, key: keyof EnvStatus) {
		return status?.[key] ? 'bg-emerald-100 text-emerald-800' : 'bg-rose-100 text-rose-800';
	}
</script>

<svelte:head>
	<title>RepoPilot</title>
</svelte:head>

<main class="flex h-screen flex-col overflow-hidden text-slate-900">
	<header class="flex h-16 items-center justify-between border-b border-slate-200 bg-white/92 px-5">
		<div class="flex items-center gap-3">
			<div class="grid size-9 place-items-center rounded-md bg-slate-950 text-white">
				<Bot size={19} />
			</div>
			<div>
				<h1 class="text-lg font-semibold">RepoPilot</h1>
				<p class="text-xs text-slate-500">{activeRepo?.ownerRepo ?? `${linkedRepos.length} linked repos`}</p>
			</div>
		</div>
		<div class="flex items-center gap-2">
			{#if activeRepo}
				<button class="flex items-center gap-2 rounded-md border border-slate-200 px-3 py-2 text-sm font-medium hover:bg-slate-50" onclick={returnToLauncher} disabled={loading !== ''}>
					<ArrowLeft size={15} />
					Repos
				</button>
				<button class="grid size-9 place-items-center rounded-md border border-slate-200 hover:bg-slate-50" onclick={refreshIssues} disabled={loading !== ''} title="Refresh issues">
					<RefreshCw size={16} class={loading === 'Loading issues' ? 'animate-spin' : ''} />
				</button>
			{/if}
			<span class={`rounded-full px-2.5 py-1 text-xs font-medium ${statusClass(env, 'ghAvailable')}`}>gh</span>
			<span class={`rounded-full px-2.5 py-1 text-xs font-medium ${statusClass(env, 'ghAuthenticated')}`}>auth</span>
			<span class={`rounded-full px-2.5 py-1 text-xs font-medium ${statusClass(env, 'codexAvailable')}`}>codex</span>
			<button class="grid size-9 place-items-center rounded-md border border-slate-200 hover:bg-slate-50" onclick={refreshEnvironment} title="Refresh local tool status">
				<RefreshCw size={16} class={loading === 'Checking local tools' ? 'animate-spin' : ''} />
			</button>
		</div>
	</header>

	{#if !activeRepo}
		<section class="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)_360px] overflow-hidden">
			<div class="min-h-0 overflow-auto p-6 scrollbar-thin">
				<div class="mb-5 flex items-center justify-between">
					<div>
						<h2 class="text-xl font-semibold">Repositories</h2>
						<p class="mt-1 text-sm text-slate-500">Select a linked local checkout to open its issue board.</p>
					</div>
					<button class="grid size-9 place-items-center rounded-md border border-slate-200 bg-white hover:bg-slate-50" onclick={async () => { linkedRepos = await loadLinkedRepos(); }} title="Refresh linked repos">
						<RefreshCw size={16} />
					</button>
				</div>

				{#if error}
					<div class="mb-4 flex gap-2 rounded-md border border-rose-200 bg-rose-50 p-3 text-sm text-rose-800">
						<CircleAlert size={17} />
						<pre class="min-w-0 whitespace-pre-wrap font-sans">{error}</pre>
					</div>
				{/if}

				{#if loading}
					<div class="mb-4 flex items-center gap-2 rounded-md border border-cyan-200 bg-cyan-50 p-3 text-sm text-cyan-900">
						<Loader2 size={16} class="animate-spin" />
						{loading}
					</div>
				{/if}

				<div class="grid grid-cols-3 gap-4">
					{#each linkedRepos as repo (repo.ownerRepo)}
						<button class="min-h-40 rounded-md border border-slate-200 bg-white p-4 text-left shadow-sm transition hover:border-cyan-600 hover:shadow-md" onclick={() => openRepo(repo)} disabled={loading !== ''}>
							<div class="mb-4 flex items-start justify-between gap-3">
								<div class="grid size-10 shrink-0 place-items-center rounded-md bg-slate-950 text-white">
									<GitFork size={18} />
								</div>
								<span class="rounded bg-cyan-50 px-2 py-1 text-xs font-medium text-cyan-800">{repo.defaultBranch}</span>
							</div>
							<div class="text-base font-semibold">{repo.ownerRepo}</div>
							<div class="mt-2 line-clamp-2 text-xs leading-5 text-slate-500">{repo.localPath}</div>
							<div class="mt-4 text-xs font-medium text-cyan-700">Open Kanban</div>
						</button>
					{:else}
						<div class="col-span-3 rounded-md border border-dashed border-slate-300 bg-white p-8 text-center">
							<div class="mx-auto mb-3 grid size-12 place-items-center rounded-md bg-slate-100 text-slate-600">
								<GitBranch size={22} />
							</div>
							<h3 class="text-base font-semibold">No linked repos</h3>
							<p class="mt-2 text-sm text-slate-500">Link a local checkout from the setup panel.</p>
						</div>
					{/each}
				</div>
			</div>

			<aside class="flex min-h-0 flex-col border-l border-slate-200 bg-white">
				<div class="border-b border-slate-200 p-4">
					<div class="mb-3 flex items-center gap-2 text-sm font-semibold">
						<GitBranch size={17} />
						Link repository
					</div>
					<div class="space-y-2">
						<div class="flex gap-2">
							<input class="min-w-0 flex-1 rounded-md border border-slate-300 px-3 py-2 text-sm" placeholder="owner" bind:value={ownerInput} />
							<button class="grid size-9 place-items-center rounded-md bg-slate-950 text-white disabled:bg-slate-400" onclick={listRepos} disabled={loading !== ''} title="List repositories">
								<RefreshCw size={15} />
							</button>
						</div>
						<select class="w-full rounded-md border border-slate-300 px-3 py-2 text-sm" bind:value={selectedRepoName}>
							<option value="">Select repository</option>
							{#each repoOptions as repo (`${repo.owner.login}/${repo.name}`)}
								<option value={`${repo.owner.login}/${repo.name}`}>{repo.owner.login}/{repo.name}</option>
							{/each}
						</select>
						<input class="w-full rounded-md border border-slate-300 px-3 py-2 text-sm" placeholder="owner/name" bind:value={repoInput} />
						<input class="w-full rounded-md border border-slate-300 px-3 py-2 text-sm" placeholder="local checkout path" bind:value={localPath} />
						<button class="flex w-full items-center justify-center gap-2 rounded-md bg-cyan-700 px-3 py-2 text-sm font-semibold text-white disabled:bg-slate-400" onclick={linkRepo} disabled={!canLink || loading !== ''}>
							<GitBranch size={15} />
							Link
						</button>
					</div>
				</div>

				<div class="min-h-0 flex-1 overflow-auto p-4 scrollbar-thin">
					<h3 class="mb-2 text-sm font-semibold">Tool status</h3>
					<div class="space-y-2 text-sm">
						<div class="flex items-center justify-between rounded-md bg-slate-50 px-3 py-2">
							<span>GitHub CLI</span>
							<span class={`rounded px-2 py-0.5 text-xs font-medium ${statusClass(env, 'ghAvailable')}`}>gh</span>
						</div>
						<div class="flex items-center justify-between rounded-md bg-slate-50 px-3 py-2">
							<span>GitHub auth</span>
							<span class={`rounded px-2 py-0.5 text-xs font-medium ${statusClass(env, 'ghAuthenticated')}`}>auth</span>
						</div>
						<div class="flex items-center justify-between rounded-md bg-slate-50 px-3 py-2">
							<span>Codex CLI</span>
							<span class={`rounded px-2 py-0.5 text-xs font-medium ${statusClass(env, 'codexAvailable')}`}>codex</span>
						</div>
					</div>
					{#if env?.authOutput}
						<pre class="mt-4 max-h-40 overflow-auto rounded-md border border-slate-200 bg-slate-50 p-3 text-xs leading-5 text-slate-600 scrollbar-thin">{env.authOutput}</pre>
					{/if}
				</div>
			</aside>
		</section>
	{:else}
		<section class="grid min-h-0 flex-1 grid-cols-[minmax(0,1fr)_420px]">
			<section class="flex min-h-0 flex-col">
				<div class="flex h-12 items-center justify-between border-b border-slate-200 bg-white/70 px-4">
					<div class="flex items-center gap-2 text-sm font-semibold">
						<ClipboardList size={16} />
						Open Issues
					</div>
					<div class="flex items-center gap-3">
						<div class="text-xs text-slate-500">{issues.length} loaded</div>
						<button class="flex items-center gap-2 rounded-md bg-slate-950 px-3 py-1.5 text-sm font-semibold text-white disabled:bg-slate-400" onclick={openNewIssue} disabled={loading !== ''}>
							<ClipboardList size={14} />
							New Issue
						</button>
					</div>
				</div>
				<div class="grid min-h-0 flex-1 grid-cols-7 gap-3 overflow-auto p-4 scrollbar-thin">
					{#each columns as column (column.id)}
						<div class="flex min-w-48 flex-col rounded-md border border-slate-200 bg-slate-50">
							<div class="flex h-10 items-center justify-between border-b border-slate-200 px-3">
								<span class="text-sm font-semibold">{column.title}</span>
								<span class="rounded bg-white px-2 py-0.5 text-xs text-slate-500">{visibleBoardCount(column.id)}</span>
							</div>
							<div
								class="min-h-0 flex-1 space-y-2 overflow-auto p-2 scrollbar-thin"
								use:dndzone={{ items: boardIssues[column.id] ?? [], flipDurationMs: 120, type: 'issues' }}
								onconsider={(event) => handleDndConsider(column.id, event)}
								onfinalize={(event) => handleDndFinalize(column.id, event)}
							>
								{#each boardIssues[column.id] ?? [] as issue (boardKey(issue))}
									<button data-is-dnd-shadow-item-hint={hasDndShadowMarker(issue)} class={`w-full rounded-md border bg-white p-3 text-left shadow-sm transition hover:border-cyan-600 ${selectedIssue?.number === issue.number ? 'border-cyan-600 ring-2 ring-cyan-100' : 'border-slate-200'}`} onclick={() => selectIssue(issue)}>
										<div class="mb-2 flex items-start justify-between gap-2">
											<span class="text-xs font-semibold text-slate-500">#{issue.number}</span>
											{#if issue.prNumber}
												<span class="rounded bg-violet-100 px-1.5 py-0.5 text-[11px] font-medium text-violet-800">PR #{issue.prNumber}</span>
											{/if}
										</div>
										<div class="line-clamp-3 text-sm font-medium leading-5">{issue.title}</div>
										{#if issue.labels?.length}
											<div class="mt-2 flex flex-wrap gap-1">
												{#each issue.labels.slice(0, 3) as label (label.name)}
													<span class="rounded bg-amber-100 px-1.5 py-0.5 text-[11px] text-amber-900">{label.name}</span>
												{/each}
											</div>
										{/if}
									</button>
								{/each}
							</div>
						</div>
					{/each}
				</div>
			</section>

			<aside class="flex min-h-0 flex-col border-l border-slate-200 bg-white">
				<div class="border-b border-slate-200 p-4">
					{#if selectedIssue}
						<div class="mb-3 flex items-start justify-between gap-3">
							<div>
								<div class="text-xs font-semibold text-slate-500">Issue #{selectedIssue.number}</div>
								<h2 class="mt-1 text-base font-semibold leading-6">{selectedIssue.title}</h2>
							</div>
							<span class="rounded-md bg-slate-100 px-2 py-1 text-xs font-medium">{selectedIssue.status}</span>
						</div>
						<div class="grid grid-cols-2 gap-2">
							<button class="flex items-center justify-center gap-2 rounded-md bg-slate-950 px-3 py-2 text-sm font-semibold text-white disabled:bg-slate-400" onclick={createPlan} disabled={!canPlanSelected}>
								<ClipboardList size={15} />
								Plan
							</button>
							<button class="flex items-center justify-center gap-2 rounded-md bg-cyan-700 px-3 py-2 text-sm font-semibold text-white disabled:bg-slate-400" onclick={implementPlan} disabled={!canImplementSelected}>
								<Play size={15} />
								Implement
							</button>
							<button class="flex items-center justify-center gap-2 rounded-md bg-emerald-700 px-3 py-2 text-sm font-semibold text-white disabled:bg-slate-400" onclick={commitAndPush} disabled={!canPushSelected}>
								<Upload size={15} />
								Push
							</button>
							<button class="flex items-center justify-center gap-2 rounded-md border border-slate-300 px-3 py-2 text-sm font-semibold hover:bg-slate-50 disabled:bg-slate-100" onclick={markReady} disabled={!canMarkReadySelected}>
								<Check size={15} />
								Ready
							</button>
							<button class="col-span-2 flex items-center justify-center gap-2 rounded-md bg-violet-700 px-3 py-2 text-sm font-semibold text-white disabled:bg-slate-400" onclick={mergePr} disabled={!canMergeSelected}>
								<GitMerge size={15} />
								Merge
							</button>
						</div>
					{:else}
						<p class="text-sm text-slate-500">Select issue</p>
					{/if}
				</div>

				{#if error}
					<div class="m-4 flex gap-2 rounded-md border border-rose-200 bg-rose-50 p-3 text-sm text-rose-800">
						<CircleAlert size={17} />
						<pre class="min-w-0 whitespace-pre-wrap font-sans">{error}</pre>
					</div>
				{/if}

				{#if loading}
					<div class="mx-4 mt-4 flex items-center gap-2 rounded-md border border-cyan-200 bg-cyan-50 p-3 text-sm text-cyan-900">
						<Loader2 size={16} class="animate-spin" />
						{loading}
					</div>
				{/if}

				<div class="min-h-0 flex-1 overflow-auto p-4 scrollbar-thin">
					<div class="mb-2 flex items-center justify-between">
						<h3 class="text-sm font-semibold">Plan</h3>
						<button class="grid size-8 place-items-center rounded-md border border-slate-200 hover:bg-slate-50 disabled:bg-slate-100" onclick={updatePrBody} disabled={!selectedIssue?.prNumber || !planMarkdown.trim() || loading !== ''} title="Update PR body">
							<Send size={14} />
						</button>
					</div>
					<textarea class="h-52 w-full resize-none rounded-md border border-slate-300 p-3 font-mono text-xs leading-5" bind:value={planMarkdown} placeholder="PLAN.md"></textarea>

					<div class="mt-4 flex items-center justify-between">
						<h3 class="text-sm font-semibold">Diff</h3>
						<Code2 size={15} class="text-slate-500" />
					</div>
					<pre class="mt-2 max-h-56 overflow-auto rounded-md border border-slate-200 bg-slate-950 p-3 text-xs leading-5 text-slate-100 scrollbar-thin">{diffText || 'No diff'}</pre>

					<div class="mt-4 flex items-center justify-between">
						<h3 class="text-sm font-semibold">Checks</h3>
						<Square size={13} class="text-slate-500" />
					</div>
					<pre class="mt-2 max-h-40 overflow-auto rounded-md border border-slate-200 bg-slate-50 p-3 text-xs leading-5 text-slate-700 scrollbar-thin">{checksText || 'No checks'}</pre>

					<div class="mt-4 flex items-center justify-between">
						<h3 class="text-sm font-semibold">Review</h3>
						<button class="rounded-md border border-slate-200 px-2 py-1 text-xs font-medium hover:bg-slate-50 disabled:bg-slate-100" onclick={loadReviews} disabled={!selectedIssue?.prNumber || loading !== ''}>Fetch</button>
					</div>
					<textarea class="mt-2 h-24 w-full resize-none rounded-md border border-slate-300 p-3 font-mono text-xs leading-5" bind:value={feedbackText} placeholder="Selected feedback"></textarea>
					<button class="mt-2 flex w-full items-center justify-center gap-2 rounded-md bg-violet-700 px-3 py-2 text-sm font-semibold text-white disabled:bg-slate-400" onclick={addressFeedback} disabled={!feedbackText.trim() || loading !== ''}>
						<Bot size={15} />
						Address
					</button>
					<pre class="mt-2 max-h-36 overflow-auto rounded-md border border-slate-200 bg-slate-50 p-3 text-xs leading-5 text-slate-700 scrollbar-thin">{reviewJson || 'No review data'}</pre>
				</div>

				<div class="h-48 border-t border-slate-200 bg-slate-950 p-3">
					<div class="mb-2 text-xs font-semibold text-slate-300">Live logs</div>
					<div class="h-36 overflow-auto font-mono text-[11px] leading-5 text-slate-200 scrollbar-thin">
						{#each logs as log, index (`${index}-${log.runId}-${log.line}`)}
							<div class={log.stream === 'stderr' ? 'text-amber-200' : log.stream === 'system' ? 'text-cyan-200' : ''}>
								<span class="text-slate-500">[{log.stream}]</span> {log.line}
							</div>
						{:else}
							<div class="text-slate-500">No logs</div>
						{/each}
					</div>
				</div>
			</aside>
		</section>
	{/if}

	{#if newIssueOpen}
		<div class="fixed inset-0 z-50 grid place-items-center bg-slate-950/35 p-6">
			<section class="w-full max-w-2xl rounded-md border border-slate-200 bg-white shadow-xl">
				<div class="flex items-center justify-between border-b border-slate-200 px-5 py-4">
					<div>
						<h2 class="text-base font-semibold">New Issue</h2>
						<p class="text-xs text-slate-500">{activeRepo?.ownerRepo}</p>
					</div>
					<button class="rounded-md border border-slate-200 px-3 py-1.5 text-sm font-medium hover:bg-slate-50" onclick={closeNewIssue} disabled={loading !== ''}>Cancel</button>
				</div>

				<div class="space-y-3 p-5">
					<input class="w-full rounded-md border border-slate-300 px-3 py-2 text-sm" placeholder="Issue title" bind:value={newIssueTitle} />
					<textarea class="h-40 w-full resize-none rounded-md border border-slate-300 p-3 text-sm leading-5" placeholder="Issue body" bind:value={newIssueBody}></textarea>

					<div class="rounded-md border border-slate-200 bg-slate-50 p-3">
						<div class="mb-3 flex items-center justify-between">
							<div class="flex items-center gap-2 text-sm font-semibold">
								<ImageIcon size={16} />
								Clipboard image
							</div>
							<div class="flex gap-2">
								<button class="rounded-md border border-slate-200 bg-white px-3 py-1.5 text-sm font-medium hover:bg-slate-50 disabled:bg-slate-100" onclick={pasteIssueImage} disabled={loading !== ''}>Paste Image</button>
								{#if newIssueImage}
									<button class="rounded-md border border-slate-200 bg-white px-3 py-1.5 text-sm font-medium hover:bg-slate-50 disabled:bg-slate-100" onclick={clearIssueImage} disabled={loading !== ''}>Remove</button>
								{/if}
							</div>
						</div>
						{#if newIssueImage}
							<div class="overflow-hidden rounded-md border border-slate-200 bg-white">
								<img class="max-h-64 w-full object-contain" src={newIssueImage.previewUrl} alt="Clipboard preview" />
							</div>
							<p class="mt-2 text-xs text-slate-500">{newIssueImage.width} x {newIssueImage.height} PNG will be uploaded as a secret gist.</p>
						{:else}
							<p class="text-sm text-slate-500">Copy a screenshot or image, then paste it here.</p>
						{/if}
					</div>
				</div>

				<div class="flex items-center justify-end gap-2 border-t border-slate-200 px-5 py-4">
					<button class="rounded-md border border-slate-200 px-3 py-2 text-sm font-medium hover:bg-slate-50" onclick={closeNewIssue} disabled={loading !== ''}>Cancel</button>
					<button class="flex items-center gap-2 rounded-md bg-cyan-700 px-4 py-2 text-sm font-semibold text-white disabled:bg-slate-400" onclick={createIssueFromModal} disabled={loading !== '' || !newIssueTitle.trim()}>
						{#if loading === 'Creating issue'}
							<Loader2 size={15} class="animate-spin" />
						{/if}
						Create
					</button>
				</div>
			</section>
		</div>
	{/if}
</main>
