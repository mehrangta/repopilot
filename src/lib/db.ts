import Database from '@tauri-apps/plugin-sql';
import type { ColumnId, Issue, LinkedRepo } from './types';

let dbPromise: Promise<Database> | undefined;

async function db() {
	dbPromise ??= Database.load('sqlite:repopilot.db');
	const database = await dbPromise;
	await database.execute(`
		CREATE TABLE IF NOT EXISTS linked_repos (
			owner_repo TEXT PRIMARY KEY,
			local_path TEXT NOT NULL,
			default_branch TEXT NOT NULL,
			url TEXT NOT NULL,
			updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
		)
	`);
	await database.execute(`
		CREATE TABLE IF NOT EXISTS issue_status (
			owner_repo TEXT NOT NULL,
			issue_number INTEGER NOT NULL,
			status TEXT NOT NULL,
			pr_number INTEGER,
			branch TEXT,
			updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
			PRIMARY KEY (owner_repo, issue_number)
		)
	`);
	await database.execute(`
		CREATE TABLE IF NOT EXISTS plans (
			owner_repo TEXT NOT NULL,
			issue_number INTEGER NOT NULL,
			plan_markdown TEXT NOT NULL,
			pr_number INTEGER,
			branch TEXT,
			updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
			PRIMARY KEY (owner_repo, issue_number)
		)
	`);
	return database;
}

export async function saveLinkedRepo(repo: LinkedRepo) {
	const database = await db();
	await database.execute(
		`INSERT INTO linked_repos (owner_repo, local_path, default_branch, url, updated_at)
		 VALUES (?, ?, ?, ?, CURRENT_TIMESTAMP)
		 ON CONFLICT(owner_repo) DO UPDATE SET
		   local_path = excluded.local_path,
		   default_branch = excluded.default_branch,
		   url = excluded.url,
		   updated_at = CURRENT_TIMESTAMP`,
		[repo.ownerRepo, repo.localPath, repo.defaultBranch, repo.url]
	);
}

export async function loadLinkedRepos() {
	const database = await db();
	return database.select<LinkedRepo[]>(
		`SELECT owner_repo AS ownerRepo, local_path AS localPath, default_branch AS defaultBranch, url
		 FROM linked_repos ORDER BY updated_at DESC`
	);
}

export async function mergeIssueStatuses(ownerRepo: string, issues: Issue[]) {
	const database = await db();
	const rows = await database.select<
		{ issueNumber: number; status: ColumnId; prNumber?: number; branch?: string }[]
	>(
		`SELECT issue_number AS issueNumber, status, pr_number AS prNumber, branch
		 FROM issue_status WHERE owner_repo = ?`,
		[ownerRepo]
	);
	const statusByIssue = new Map(rows.map((row) => [row.issueNumber, row]));
	return issues.map((issue) => ({
		...issue,
		status: statusByIssue.get(issue.number)?.status ?? issue.status,
		prNumber: statusByIssue.get(issue.number)?.prNumber,
		branch: statusByIssue.get(issue.number)?.branch
	}));
}

export async function setIssueStatus(
	ownerRepo: string,
	issueNumber: number,
	status: ColumnId,
	metadata: { prNumber?: number; branch?: string; clearMetadata?: boolean } = {}
) {
	const database = await db();
	if (metadata.clearMetadata) {
		await database.execute(
			`INSERT INTO issue_status (owner_repo, issue_number, status, pr_number, branch, updated_at)
			 VALUES (?, ?, ?, NULL, NULL, CURRENT_TIMESTAMP)
			 ON CONFLICT(owner_repo, issue_number) DO UPDATE SET
			   status = excluded.status,
			   pr_number = NULL,
			   branch = NULL,
			   updated_at = CURRENT_TIMESTAMP`,
			[ownerRepo, issueNumber, status]
		);
		return;
	}
	await database.execute(
		`INSERT INTO issue_status (owner_repo, issue_number, status, pr_number, branch, updated_at)
		 VALUES (?, ?, ?, ?, ?, CURRENT_TIMESTAMP)
		 ON CONFLICT(owner_repo, issue_number) DO UPDATE SET
		   status = excluded.status,
		   pr_number = COALESCE(excluded.pr_number, issue_status.pr_number),
		   branch = COALESCE(excluded.branch, issue_status.branch),
		   updated_at = CURRENT_TIMESTAMP`,
		[ownerRepo, issueNumber, status, metadata.prNumber ?? null, metadata.branch ?? null]
	);
}

export async function savePlan(
	ownerRepo: string,
	issueNumber: number,
	planMarkdown: string,
	metadata: { prNumber?: number; branch?: string }
) {
	const database = await db();
	await database.execute(
		`INSERT INTO plans (owner_repo, issue_number, plan_markdown, pr_number, branch, updated_at)
		 VALUES (?, ?, ?, ?, ?, CURRENT_TIMESTAMP)
		 ON CONFLICT(owner_repo, issue_number) DO UPDATE SET
		   plan_markdown = excluded.plan_markdown,
		   pr_number = excluded.pr_number,
		   branch = excluded.branch,
		   updated_at = CURRENT_TIMESTAMP`,
		[ownerRepo, issueNumber, planMarkdown, metadata.prNumber ?? null, metadata.branch ?? null]
	);
}

export async function loadPlan(ownerRepo: string, issueNumber: number) {
	const database = await db();
	const rows = await database.select<
		{ planMarkdown: string; prNumber?: number; branch?: string }[]
	>(
		`SELECT plan_markdown AS planMarkdown, pr_number AS prNumber, branch
		 FROM plans WHERE owner_repo = ? AND issue_number = ?`,
		[ownerRepo, issueNumber]
	);
	return rows[0];
}
