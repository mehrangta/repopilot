import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type {
	CommitResult,
	ClipboardIssueImage,
	EnvStatus,
	ImplementationResult,
	Issue,
	LinkedRepo,
	PlanResult,
	RepoOption,
	WorkflowEvent
} from './types';

const tauriInvoke = <T>(command: string, args?: Record<string, unknown>) => invoke<T>(command, args);

export function onWorkflowLog(handler: (event: WorkflowEvent) => void) {
	return listen<WorkflowEvent>('workflow://log', (event) => handler(event.payload));
}

export const api = {
	checkEnvironment: () => tauriInvoke<EnvStatus>('check_environment'),
	listRepos: (owner: string) => tauriInvoke<RepoOption[]>('list_repositories', { owner }),
	verifyRepoLink: (ownerRepo: string, localPath: string) =>
		tauriInvoke<LinkedRepo>('verify_repo_link', { ownerRepo, localPath }),
	listIssues: (ownerRepo: string) => tauriInvoke<Issue[]>('list_issues', { ownerRepo }),
	viewIssue: (ownerRepo: string, issueNumber: number) =>
		tauriInvoke<Issue>('view_issue', { ownerRepo, issueNumber }),
	createIssue: (input: {
		ownerRepo: string;
		title: string;
		body: string;
		image?: ClipboardIssueImage;
	}) => tauriInvoke<Issue>('create_issue', { request: input }),
	createPlan: (input: {
		ownerRepo: string;
		issueNumber: number;
		issueTitle: string;
		repoPath: string;
		commentOnIssue: boolean;
	}) => tauriInvoke<PlanResult>('create_plan', { request: input }),
	implementPlan: (input: {
		ownerRepo: string;
		issueNumber: number;
		issueTitle: string;
		repoPath: string;
		baseBranch: string;
		planMarkdown: string;
	}) => tauriInvoke<ImplementationResult>('implement_plan', { request: input }),
	commitAndPush: (input: {
		ownerRepo: string;
		repoPath: string;
		issueNumber: number;
		issueTitle: string;
		branch: string;
		baseBranch: string;
	}) => tauriInvoke<CommitResult>('commit_and_push', { request: input }),
	updatePrBody: (ownerRepo: string, prNumber: number, repoPath: string, body: string) =>
		tauriInvoke<void>('update_pr_body', { ownerRepo, prNumber, repoPath, body }),
	reviewThreads: (ownerRepo: string, prNumber: number) =>
		tauriInvoke<unknown>('review_threads', { ownerRepo, prNumber }),
	addressFeedback: (input: {
		ownerRepo: string;
		prNumber: number;
		repoPath: string;
		feedback: string;
	}) => tauriInvoke<ImplementationResult>('address_feedback', { request: input }),
	markReady: (ownerRepo: string, prNumber: number) =>
		tauriInvoke<void>('mark_pr_ready', { ownerRepo, prNumber }),
	mergePr: (ownerRepo: string, prNumber: number, repoPath: string, baseBranch: string) =>
		tauriInvoke<void>('merge_pr', { ownerRepo, prNumber, repoPath, baseBranch })
};
