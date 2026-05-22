export type ColumnId =
	| 'backlog'
	| 'ready'
	| 'planning'
	| 'plan-review'
	| 'implementation'
	| 'code-review'
	| 'done';

export const columns: { id: ColumnId; title: string }[] = [
	{ id: 'backlog', title: 'Backlog' },
	{ id: 'ready', title: 'Ready' },
	{ id: 'planning', title: 'Planning' },
	{ id: 'plan-review', title: 'Plan Review' },
	{ id: 'implementation', title: 'Implementation' },
	{ id: 'code-review', title: 'Code Review' },
	{ id: 'done', title: 'Done' }
];

export type EnvStatus = {
	ghAvailable: boolean;
	ghVersion: string;
	ghAuthenticated: boolean;
	authOutput: string;
	gitAvailable: boolean;
	gitVersion: string;
	codexAvailable: boolean;
	codexVersion: string;
};

export type RepoOption = {
	name: string;
	owner: { login: string };
	defaultBranchRef?: { name: string } | null;
	url?: string | null;
};

export type LinkedRepo = {
	ownerRepo: string;
	localPath: string;
	defaultBranch: string;
	url: string;
};

export type Issue = {
	id: string;
	number: number;
	title: string;
	status: ColumnId;
	labels: { name: string; color?: string }[];
	assignees: { login: string }[];
	createdAt: string;
	updatedAt: string;
	url: string;
	body?: string;
	comments?: unknown[];
	prNumber?: number;
	branch?: string;
};

export type ClipboardIssueImage = {
	filename: string;
	rgba: number[];
	width: number;
	height: number;
};

export type WorkflowEvent = {
	runId: string;
	stream: 'system' | 'stdout' | 'stderr';
	line: string;
};

export type PlanResult = {
	runId: string;
	planMarkdown: string;
	commented: boolean;
};

export type ImplementationResult = {
	runId: string;
	branch: string;
	diff: string;
	checks: string;
};

export type CommitResult = {
	commit: string;
	pushed: boolean;
	prNumber?: number;
	prUrl?: string;
};
