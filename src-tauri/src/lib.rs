use git2::Repository;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    env, fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Stdio,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Emitter};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EnvStatus {
    gh_available: bool,
    gh_version: String,
    gh_authenticated: bool,
    auth_output: String,
    git_available: bool,
    git_version: String,
    codex_available: bool,
    codex_version: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct WorkflowEvent {
    run_id: String,
    stream: String,
    line: String,
}

#[derive(Debug)]
struct CommandOutput {
    stdout: String,
    stderr: String,
}

#[derive(Debug)]
struct PrLookup {
    number: Option<u64>,
    url: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LinkedRepo {
    owner_repo: String,
    local_path: String,
    default_branch: String,
    url: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanRequest {
    owner_repo: String,
    issue_number: u64,
    issue_title: String,
    repo_path: String,
    comment_on_issue: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanResult {
    run_id: String,
    plan_markdown: String,
    commented: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImplementRequest {
    owner_repo: String,
    issue_number: u64,
    issue_title: String,
    repo_path: String,
    base_branch: String,
    plan_markdown: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitRequest {
    owner_repo: String,
    repo_path: String,
    issue_number: u64,
    issue_title: String,
    branch: String,
    base_branch: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImplementationResult {
    run_id: String,
    branch: String,
    diff: String,
    checks: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct CommitResult {
    commit: String,
    pushed: bool,
    pr_number: Option<u64>,
    pr_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClipboardIssueImage {
    filename: String,
    rgba: Vec<u8>,
    width: u32,
    height: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateIssueRequest {
    owner_repo: String,
    title: String,
    body: String,
    image: Option<ClipboardIssueImage>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FeedbackRequest {
    owner_repo: String,
    pr_number: u64,
    repo_path: String,
    feedback: String,
}

#[tauri::command]
fn check_environment() -> EnvStatus {
    let gh = probe_command("gh", &["--version"]);
    let auth = probe_command("gh", &["auth", "status"]);
    let git = probe_command("git", &["--version"]);
    let codex = probe_command("codex", &["--version"]);

    EnvStatus {
        gh_available: gh.0,
        gh_version: first_line(&gh.1),
        gh_authenticated: auth.0,
        auth_output: if auth.1.is_empty() { auth.2 } else { auth.1 },
        git_available: git.0,
        git_version: first_line(&git.1),
        codex_available: codex.0,
        codex_version: first_line(&codex.1),
    }
}

#[tauri::command]
async fn list_repositories(owner: String) -> Result<Vec<Value>, String> {
    validate_owner(&owner)?;
    let out = run_capture(
        "gh",
        &[
            "repo",
            "list",
            &owner,
            "--limit",
            "200",
            "--json",
            "name,owner,defaultBranchRef,url",
        ],
        None,
    )
    .await?;
    parse_json_array(&out.stdout)
}

#[tauri::command(rename_all = "camelCase")]
async fn verify_repo_link(owner_repo: String, local_path: String) -> Result<LinkedRepo, String> {
    validate_owner_repo(&owner_repo)?;
    let repo_path = canonical_repo_path(&local_path)?;
    let origin_url = {
        let repo =
            Repository::open(&repo_path).map_err(|err| format!("Git repo open failed: {err}"))?;
        let origin = repo
            .find_remote("origin")
            .map_err(|err| format!("Missing origin remote: {err}"))?;
        origin.url().unwrap_or_default().to_string()
    };
    let view = run_capture(
        "gh",
        &[
            "repo",
            "view",
            &owner_repo,
            "--json",
            "url,sshUrl,defaultBranchRef",
        ],
        Some(&repo_path),
    )
    .await?;
    let value: Value = serde_json::from_str(&view.stdout).map_err(|err| err.to_string())?;
    let url = value["url"].as_str().unwrap_or_default().to_string();
    let ssh_url = value["sshUrl"].as_str().unwrap_or_default().to_string();
    if !remote_matches(&origin_url, &url, &ssh_url) {
        return Err(format!(
            "origin remote does not match {owner_repo}. origin={origin_url}, github={url}"
        ));
    }
    let default_branch = value["defaultBranchRef"]["name"]
        .as_str()
        .unwrap_or("main")
        .to_string();
    Ok(LinkedRepo {
        owner_repo,
        local_path: repo_path.display().to_string(),
        default_branch,
        url,
    })
}

#[tauri::command(rename_all = "camelCase")]
async fn list_issues(owner_repo: String) -> Result<Vec<Value>, String> {
    validate_owner_repo(&owner_repo)?;
    let out = run_capture(
        "gh",
        &[
            "issue",
            "list",
            "-R",
            &owner_repo,
            "--state",
            "open",
            "--limit",
            "200",
            "--json",
            "number,title,labels,assignees,createdAt,updatedAt,url",
        ],
        None,
    )
    .await?;
    let mut issues = parse_json_array(&out.stdout)?;
    for issue in &mut issues {
        issue["id"] = format!("issue-{}", issue["number"].as_u64().unwrap_or_default()).into();
        issue["status"] = "backlog".into();
    }
    Ok(issues)
}

#[tauri::command(rename_all = "camelCase")]
async fn view_issue(owner_repo: String, issue_number: u64) -> Result<Value, String> {
    validate_owner_repo(&owner_repo)?;
    let out = run_capture(
        "gh",
        &[
            "issue",
            "view",
            "-R",
            &owner_repo,
            &issue_number.to_string(),
            "--json",
            "title,body,labels,comments,url,assignees,createdAt,updatedAt",
        ],
        None,
    )
    .await?;
    let mut issue: Value = serde_json::from_str(&out.stdout).map_err(|err| err.to_string())?;
    issue["id"] = format!("issue-{issue_number}").into();
    issue["number"] = issue_number.into();
    issue["status"] = "backlog".into();
    Ok(issue)
}

#[tauri::command]
async fn create_issue(request: CreateIssueRequest) -> Result<Value, String> {
    validate_owner_repo(&request.owner_repo)?;
    let title = request.title.trim();
    if title.is_empty() {
        return Err("Issue title is required".to_string());
    }

    let mut body = request.body.trim().to_string();
    if let Some(image) = request.image {
        let gist_url = upload_issue_image(&request.owner_repo, image).await?;
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&format!("![clipboard image]({gist_url})"));
    }

    let out = run_capture(
        "gh",
        &[
            "issue",
            "create",
            "-R",
            &request.owner_repo,
            "--title",
            title,
            "--body",
            &body,
        ],
        None,
    )
    .await?;
    let url = first_http_url(&out.stdout).ok_or_else(|| "Issue URL missing".to_string())?;
    let issue_number = issue_number_from_url(&url)?;
    view_issue(request.owner_repo, issue_number).await
}

#[tauri::command]
async fn create_plan(app: AppHandle, request: PlanRequest) -> Result<PlanResult, String> {
    validate_owner_repo(&request.owner_repo)?;
    let repo_path = canonical_repo_path(&request.repo_path)?;
    let run_id = new_run_id("plan", request.issue_number);

    let issue = view_issue(request.owner_repo.clone(), request.issue_number).await?;
    let context = collect_context(&repo_path);
    let prompt = planning_prompt(&request, &issue, &context);
    emit_log(&app, &run_id, "system", "Running codex planning sandbox");
    let codex = run_logged(
        &app,
        &run_id,
        "codex",
        &[
            "exec",
            "--json",
            "--model",
            "gpt-5.4",
            "--sandbox",
            "read-only",
            "-C",
            repo_path.to_string_lossy().as_ref(),
            "-",
        ],
        Some(&repo_path),
        Some(&prompt),
    )
    .await?;
    let plan = extract_codex_text(&codex.stdout);

    let mut commented = false;
    if request.comment_on_issue {
        emit_log(&app, &run_id, "system", "Posting plan to issue");
        run_logged(
            &app,
            &run_id,
            "gh",
            &[
                "issue",
                "comment",
                "-R",
                &request.owner_repo,
                &request.issue_number.to_string(),
                "--body",
                &plan,
            ],
            Some(&repo_path),
            None,
        )
        .await?;
        commented = true;
    }

    Ok(PlanResult {
        run_id,
        plan_markdown: plan,
        commented,
    })
}

#[tauri::command]
async fn implement_plan(
    app: AppHandle,
    request: ImplementRequest,
) -> Result<ImplementationResult, String> {
    validate_owner_repo(&request.owner_repo)?;
    let repo_path = canonical_repo_path(&request.repo_path)?;
    let branch = format!(
        "repopilot/issue-{}-{}",
        request.issue_number,
        slugify(&request.issue_title)
    );
    validate_branch(&branch)?;
    let run_id = new_run_id("implement", request.issue_number);
    let prompt = implementation_prompt(&request, &repo_path);

    emit_log(&app, &run_id, "system", "Creating implementation branch");
    run_logged(&app, &run_id, "git", &["fetch"], Some(&repo_path), None).await?;
    run_logged(
        &app,
        &run_id,
        "git",
        &["checkout", &request.base_branch],
        Some(&repo_path),
        None,
    )
    .await?;
    run_logged(&app, &run_id, "git", &["pull"], Some(&repo_path), None).await?;
    run_logged(
        &app,
        &run_id,
        "git",
        &["checkout", "-B", &branch],
        Some(&repo_path),
        None,
    )
    .await?;

    emit_log(
        &app,
        &run_id,
        "system",
        "Running codex implementation sandbox",
    );
    run_logged(
        &app,
        &run_id,
        "codex",
        &[
            "--ask-for-approval",
            "never",
            "exec",
            "--json",
            "--model",
            "gpt-5.5",
            "--sandbox",
            "workspace-write",
            "-C",
            repo_path.to_string_lossy().as_ref(),
            "-",
        ],
        Some(&repo_path),
        Some(&prompt),
    )
    .await?;

    let checks = run_validation(&app, &run_id, &repo_path).await;
    let diff = run_logged(
        &app,
        &run_id,
        "git",
        &["diff", "--"],
        Some(&repo_path),
        None,
    )
    .await?
    .stdout;

    Ok(ImplementationResult {
        run_id,
        branch,
        diff,
        checks,
    })
}

#[tauri::command]
async fn commit_and_push(app: AppHandle, request: CommitRequest) -> Result<CommitResult, String> {
    validate_owner_repo(&request.owner_repo)?;
    let repo_path = canonical_repo_path(&request.repo_path)?;
    validate_branch(&request.branch)?;
    let run_id = new_run_id("push", request.issue_number);
    run_logged(&app, &run_id, "git", &["add", "-A"], Some(&repo_path), None).await?;
    run_logged(
        &app,
        &run_id,
        "git",
        &[
            "commit",
            "-m",
            &format!(
                "Implement issue #{}: {}",
                request.issue_number,
                short_title(&request.issue_title)
            ),
        ],
        Some(&repo_path),
        None,
    )
    .await?;
    run_logged(
        &app,
        &run_id,
        "git",
        &["push", "-u", "origin", &request.branch],
        Some(&repo_path),
        None,
    )
    .await?;
    let existing_pr = lookup_pr(&request.owner_repo, &request.branch, &repo_path)
        .await
        .ok();
    let (pr_number, pr_url) = match existing_pr {
        Some(pr) => (pr.number, pr.url),
        None => {
            emit_log(&app, &run_id, "system", "Opening draft implementation PR");
            let pr_title = format!("{} (RepoPilot)", short_title(&request.issue_title));
            let pr_body = format!(
                "Implements #{}.\n\nGenerated from the approved issue plan.",
                request.issue_number
            );
            let pr = run_logged(
                &app,
                &run_id,
                "gh",
                &[
                    "pr",
                    "create",
                    "-R",
                    &request.owner_repo,
                    "--draft",
                    "--title",
                    &pr_title,
                    "--base",
                    &request.base_branch,
                    "--head",
                    &request.branch,
                    "--body",
                    &pr_body,
                ],
                Some(&repo_path),
                None,
            )
            .await?;
            (
                lookup_pr(&request.owner_repo, &request.branch, &repo_path)
                    .await
                    .ok()
                    .and_then(|pr| pr.number),
                first_http_url(&pr.stdout),
            )
        }
    };
    let sha = run_capture("git", &["rev-parse", "HEAD"], Some(&repo_path)).await?;
    Ok(CommitResult {
        commit: sha.stdout.trim().to_string(),
        pushed: true,
        pr_number,
        pr_url,
    })
}

#[tauri::command(rename_all = "camelCase")]
async fn update_pr_body(
    app: AppHandle,
    owner_repo: String,
    pr_number: u64,
    repo_path: String,
    body: String,
) -> Result<(), String> {
    validate_owner_repo(&owner_repo)?;
    let repo_path = canonical_repo_path(&repo_path)?;
    let summary = repo_path.join("SUMMARY.md");
    fs::write(&summary, body).map_err(|err| format!("SUMMARY.md write failed: {err}"))?;
    let run_id = new_run_id("pr-body", pr_number);
    run_logged(
        &app,
        &run_id,
        "gh",
        &[
            "pr",
            "edit",
            "-R",
            &owner_repo,
            &pr_number.to_string(),
            "--body-file",
            "SUMMARY.md",
        ],
        Some(&repo_path),
        None,
    )
    .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn review_threads(owner_repo: String, pr_number: u64) -> Result<Value, String> {
    validate_owner_repo(&owner_repo)?;
    let args = [
        "pr",
        "view",
        "-R",
        &owner_repo,
        &pr_number.to_string(),
        "--json",
        "reviewThreads,comments,reviews",
    ];
    match run_capture("gh", &args, None).await {
        Ok(out) => serde_json::from_str(&out.stdout).map_err(|err| err.to_string()),
        Err(_) => {
            let fallback = run_capture(
                "gh",
                &[
                    "pr",
                    "view",
                    "-R",
                    &owner_repo,
                    &pr_number.to_string(),
                    "--json",
                    "comments,reviews",
                ],
                None,
            )
            .await?;
            serde_json::from_str(&fallback.stdout).map_err(|err| err.to_string())
        }
    }
}

#[tauri::command]
async fn address_feedback(
    app: AppHandle,
    request: FeedbackRequest,
) -> Result<ImplementationResult, String> {
    validate_owner_repo(&request.owner_repo)?;
    let repo_path = canonical_repo_path(&request.repo_path)?;
    let run_id = new_run_id("feedback", request.pr_number);
    let prompt = format!(
        "You are RepoPilot implementation agent. Apply ONLY this selected PR feedback. \
		 Stay inside the workspace. Run checks if appropriate. Do not commit or push.\n\n\
		 Repo: {}\nPR: #{}\nFeedback:\n{}",
        request.owner_repo, request.pr_number, request.feedback
    );
    run_logged(
        &app,
        &run_id,
        "codex",
        &[
            "--ask-for-approval",
            "never",
            "exec",
            "--json",
            "--model",
            "gpt-5.5",
            "--sandbox",
            "workspace-write",
            "-C",
            repo_path.to_string_lossy().as_ref(),
            "-",
        ],
        Some(&repo_path),
        Some(&prompt),
    )
    .await?;
    let checks = run_validation(&app, &run_id, &repo_path).await;
    let diff = run_logged(
        &app,
        &run_id,
        "git",
        &["diff", "--"],
        Some(&repo_path),
        None,
    )
    .await?
    .stdout;
    let branch = run_capture(
        "git",
        &["rev-parse", "--abbrev-ref", "HEAD"],
        Some(&repo_path),
    )
    .await
    .map(|out| out.stdout.trim().to_string())
    .unwrap_or_default();
    Ok(ImplementationResult {
        run_id,
        branch,
        diff,
        checks,
    })
}

#[tauri::command(rename_all = "camelCase")]
async fn mark_pr_ready(app: AppHandle, owner_repo: String, pr_number: u64) -> Result<(), String> {
    validate_owner_repo(&owner_repo)?;
    let run_id = new_run_id("ready", pr_number);
    run_logged(
        &app,
        &run_id,
        "gh",
        &["pr", "ready", "-R", &owner_repo, &pr_number.to_string()],
        None,
        None,
    )
    .await?;
    Ok(())
}

#[tauri::command(rename_all = "camelCase")]
async fn merge_pr(
    app: AppHandle,
    owner_repo: String,
    pr_number: u64,
    repo_path: String,
    base_branch: String,
) -> Result<(), String> {
    validate_owner_repo(&owner_repo)?;
    validate_branch(&base_branch)?;
    let repo_path = canonical_repo_path(&repo_path)?;
    let run_id = new_run_id("merge", pr_number);

    emit_log(&app, &run_id, "system", "Switching to base branch before merge");
    run_logged(
        &app,
        &run_id,
        "git",
        &["checkout", &base_branch],
        Some(&repo_path),
        None,
    )
    .await?;
    run_logged(&app, &run_id, "git", &["pull"], Some(&repo_path), None).await?;

    emit_log(&app, &run_id, "system", "Merging implementation PR");
    run_logged(
        &app,
        &run_id,
        "gh",
        &[
            "pr",
            "merge",
            "-R",
            &owner_repo,
            &pr_number.to_string(),
            "--merge",
            "--delete-branch",
        ],
        Some(&repo_path),
        None,
    )
    .await?;
    run_logged(&app, &run_id, "git", &["pull"], Some(&repo_path), None).await?;
    Ok(())
}

pub fn run() {
    let migrations = vec![tauri_plugin_sql::Migration {
        version: 1,
        description: "create_repopilot_tables",
        sql: "
			CREATE TABLE IF NOT EXISTS linked_repos (
				owner_repo TEXT PRIMARY KEY,
				local_path TEXT NOT NULL,
				default_branch TEXT NOT NULL,
				url TEXT NOT NULL,
				updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
			);
			CREATE TABLE IF NOT EXISTS issue_status (
				owner_repo TEXT NOT NULL,
				issue_number INTEGER NOT NULL,
				status TEXT NOT NULL,
				pr_number INTEGER,
				branch TEXT,
				updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
				PRIMARY KEY (owner_repo, issue_number)
			);
			CREATE TABLE IF NOT EXISTS plans (
				owner_repo TEXT NOT NULL,
				issue_number INTEGER NOT NULL,
				plan_markdown TEXT NOT NULL,
				pr_number INTEGER,
				branch TEXT,
				updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
				PRIMARY KEY (owner_repo, issue_number)
			);
		",
        kind: tauri_plugin_sql::MigrationKind::Up,
    }];

    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(
            tauri_plugin_sql::Builder::default()
                .add_migrations("sqlite:repopilot.db", migrations)
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            check_environment,
            list_repositories,
            verify_repo_link,
            list_issues,
            view_issue,
            create_issue,
            create_plan,
            implement_plan,
            commit_and_push,
            update_pr_body,
            review_threads,
            address_feedback,
            mark_pr_ready,
            merge_pr
        ])
        .run(tauri::generate_context!())
        .expect("error while running RepoPilot");
}

fn probe_command(program: &str, args: &[&str]) -> (bool, String, String) {
    match std::process::Command::new(resolve_program(program))
        .args(args)
        .output()
    {
        Ok(output) => (
            output.status.success(),
            String::from_utf8_lossy(&output.stdout).to_string(),
            String::from_utf8_lossy(&output.stderr).to_string(),
        ),
        Err(err) => (false, String::new(), err.to_string()),
    }
}

async fn run_capture(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
) -> Result<CommandOutput, String> {
    let mut command = Command::new(resolve_program(program));
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = command
        .output()
        .await
        .map_err(|err| format!("{program} failed to start: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if output.status.success() {
        Ok(CommandOutput { stdout, stderr })
    } else {
        Err(format!(
            "{program} exited with {}: {}{}",
            output.status.code().unwrap_or(-1),
            stdout,
            stderr
        ))
    }
}

async fn run_logged(
    app: &AppHandle,
    run_id: &str,
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    stdin_text: Option<&str>,
) -> Result<CommandOutput, String> {
    validate_program(program)?;
    emit_log(
        app,
        run_id,
        "system",
        &format!("$ {} {}", program, args.join(" ")),
    );
    let mut command = Command::new(resolve_program(program));
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if stdin_text.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let mut child = command
        .spawn()
        .map_err(|err| format!("{program} failed to start: {err}"))?;

    if let Some(text) = stdin_text {
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .await
                .map_err(|err| format!("{program} stdin write failed: {err}"))?;
        }
    }

    let stdout_task = read_stream(
        app.clone(),
        run_id.to_string(),
        "stdout",
        child.stdout.take(),
    );
    let stderr_task = read_stream(
        app.clone(),
        run_id.to_string(),
        "stderr",
        child.stderr.take(),
    );
    let status = child
        .wait()
        .await
        .map_err(|err| format!("{program} wait failed: {err}"))?;
    let stdout = stdout_task.await.unwrap_or_default();
    let stderr = stderr_task.await.unwrap_or_default();

    if status.success() {
        Ok(CommandOutput { stdout, stderr })
    } else {
        Err(format!(
            "{program} exited with {}: {}{}",
            status.code().unwrap_or(-1),
            stdout,
            stderr
        ))
    }
}

fn read_stream<R>(
    app: AppHandle,
    run_id: String,
    stream: &'static str,
    reader: Option<R>,
) -> tauri::async_runtime::JoinHandle<String>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tauri::async_runtime::spawn(async move {
        let Some(reader) = reader else {
            return String::new();
        };
        let mut lines = BufReader::new(reader).lines();
        let mut collected = String::new();
        while let Ok(Some(line)) = lines.next_line().await {
            collected.push_str(&line);
            collected.push('\n');
            for display_line in display_log_lines(stream, &line) {
                emit_log(&app, &run_id, stream, &display_line);
            }
        }
        collected
    })
}

fn display_log_lines(stream: &str, line: &str) -> Vec<String> {
    if stream != "stdout" {
        return vec![line.to_string()];
    }

    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return vec![line.to_string()];
    }

    match serde_json::from_str::<Value>(trimmed) {
        Ok(value) => format_codex_event(&value).unwrap_or_else(|| {
            let event = value
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            vec![format!("Codex event: {event}")]
        }),
        Err(_) => vec![line.to_string()],
    }
}

fn format_codex_event(value: &Value) -> Option<Vec<String>> {
    let event_type = value
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let item = value.get("item");
    let item_type = item
        .and_then(|item| item.get("type"))
        .and_then(Value::as_str)
        .unwrap_or_default();

    match (event_type, item_type) {
        ("item.started", "command_execution") => item.map(|item| {
            vec![format!(
                "Command started: {}",
                clean_command(
                    item.get("command")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                )
            )]
        }),
        ("item.completed", "command_execution") => item.map(format_command_completion),
        ("item.completed", "agent_message") => item
            .and_then(|item| item.get("text"))
            .and_then(Value::as_str)
            .map(|text| multiline_log("Agent message", text, 120)),
        _ => value
            .get("message")
            .and_then(Value::as_str)
            .map(|message| vec![format!("Codex {event_type}: {message}")]),
    }
}

fn format_command_completion(item: &Value) -> Vec<String> {
    let command = clean_command(
        item.get("command")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let status = item
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("completed");
    let exit = item
        .get("exit_code")
        .and_then(Value::as_i64)
        .map(|code| format!(" exit {code}"))
        .unwrap_or_default();
    let mut lines = vec![format!("Command {status}{exit}: {command}")];

    if let Some(output) = item.get("aggregated_output").and_then(Value::as_str) {
        lines.extend(multiline_log("Output", output, 120));
    }

    lines
}

fn multiline_log(label: &str, text: &str, max_lines: usize) -> Vec<String> {
    let mut lines = vec![format!("{label}:")];
    let output_lines: Vec<_> = text.trim_end().lines().collect();
    for line in output_lines.iter().take(max_lines) {
        lines.push((*line).to_string());
    }
    if output_lines.len() > max_lines {
        lines.push(format!(
            "... {} more lines truncated",
            output_lines.len() - max_lines
        ));
    }
    lines
}

fn clean_command(command: &str) -> String {
    let trimmed = command.trim();
    if let Some(index) = trimmed.find(" -Command ") {
        let launcher = &trimmed[..index].to_ascii_lowercase();
        if launcher.contains("pwsh") || launcher.contains("powershell") {
            return trim_outer_quotes(&trimmed[index + " -Command ".len()..]).to_string();
        }
    }
    trim_outer_quotes(trimmed).to_string()
}

fn trim_outer_quotes(value: &str) -> &str {
    let trimmed = value.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'\'' && last == b'\'') || (first == b'"' && last == b'"') {
            return &trimmed[1..trimmed.len() - 1];
        }
    }
    trimmed
}

async fn run_validation(app: &AppHandle, run_id: &str, repo_path: &Path) -> String {
    let mut output = String::new();
    for (program, args) in validation_commands(repo_path) {
        match run_logged(app, run_id, &program, &args, Some(repo_path), None).await {
            Ok(result) => {
                output.push_str(&format!("$ {} {}\n", program, args.join(" ")));
                output.push_str(&result.stdout);
                output.push_str(&result.stderr);
            }
            Err(err) => {
                output.push_str(&format!("$ {} {}\n{err}\n", program, args.join(" ")));
            }
        }
    }
    output
}

fn validation_commands(repo_path: &Path) -> Vec<(String, Vec<&'static str>)> {
    if repo_path.join("package.json").exists() {
        if repo_path.join("bun.lock").exists() {
            return vec![
                ("bun".to_string(), vec!["run", "check"]),
                ("bun".to_string(), vec!["run", "build"]),
            ];
        }
        if repo_path.join("pnpm-lock.yaml").exists() {
            return vec![
                ("pnpm".to_string(), vec!["run", "check"]),
                ("pnpm".to_string(), vec!["run", "build"]),
            ];
        }
        return vec![
            ("npm".to_string(), vec!["run", "check"]),
            ("npm".to_string(), vec!["run", "build"]),
        ];
    }
    if repo_path.join("Cargo.toml").exists() {
        return vec![("cargo".to_string(), vec!["check"])];
    }
    Vec::new()
}

fn emit_log(app: &AppHandle, run_id: &str, stream: &str, line: &str) {
    let _ = app.emit(
        "workflow://log",
        WorkflowEvent {
            run_id: run_id.to_string(),
            stream: stream.to_string(),
            line: line.to_string(),
        },
    );
}

fn collect_context(repo_path: &Path) -> String {
    let files = [
        "README.md",
        "package.json",
        "Cargo.toml",
        "pyproject.toml",
        "requirements.txt",
        "go.mod",
        "src-tauri/Cargo.toml",
    ];
    let mut context = String::new();
    for file in files {
        let path = repo_path.join(file);
        if let Ok(meta) = fs::metadata(&path) {
            if meta.len() <= 24_000 {
                if let Ok(text) = fs::read_to_string(&path) {
                    context.push_str(&format!("\n--- {file} ---\n{text}\n"));
                }
            }
        }
    }
    context.push_str("\n--- key dirs ---\n");
    for dir in ["src", "app", "packages", "crates", "tests"] {
        let path = repo_path.join(dir);
        if path.exists() {
            context.push_str(&format!("{dir}/\n"));
            if let Ok(entries) = fs::read_dir(path) {
                for entry in entries.flatten().take(80) {
                    context.push_str(&format!("  {}\n", entry.file_name().to_string_lossy()));
                }
            }
        }
    }
    context
}

fn planning_prompt(request: &PlanRequest, issue: &Value, context: &str) -> String {
    format!(
        "You are RepoPilot (planning only). Produce: Summary, Assumptions, Open Qs,\n\
		 Steps, Files to change/add, Tests, Risks, Validation cmds, Rollback, Acceptance.\n\
		 Do not edit files.\n\n\
		 Issue #{}: {}\n\n{}\n\nRepo context:\n{}",
        request.issue_number,
        request.issue_title,
        serde_json::to_string_pretty(issue).unwrap_or_default(),
        context
    )
}

fn implementation_prompt(request: &ImplementRequest, repo_path: &Path) -> String {
    format!(
        "You are RepoPilot implementation agent. Apply ONLY the approved plan below\n\
		 as small, reviewable changes. Stay inside the workspace. Run tests/lint/typecheck/build\n\
		 as appropriate. Do not commit or push.\n\n\
		 Repo: {}\nIssue #{}: {}\n\n\
		 Approved Plan:\n{}\n\n\
		 Project scripts/tooling:\n{}",
        request.owner_repo,
        request.issue_number,
        request.issue_title,
        request.plan_markdown,
        tooling_context(repo_path)
    )
}

fn tooling_context(repo_path: &Path) -> String {
    let package_json = repo_path.join("package.json");
    if let Ok(text) = fs::read_to_string(package_json) {
        return text;
    }
    let cargo_toml = repo_path.join("Cargo.toml");
    if let Ok(text) = fs::read_to_string(cargo_toml) {
        return text;
    }
    "No package metadata detected".to_string()
}

fn extract_codex_text(raw: &str) -> String {
    let mut text = String::new();
    for line in raw.lines() {
        if let Ok(value) = serde_json::from_str::<Value>(line) {
            collect_text_fields(&value, &mut text);
        }
    }
    if text.trim().is_empty() {
        raw.to_string()
    } else {
        text
    }
}

fn collect_text_fields(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            for key in ["text", "content", "message", "delta", "output"] {
                if let Some(Value::String(text)) = map.get(key) {
                    if !text.trim().is_empty() {
                        out.push_str(text);
                        if !text.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                }
            }
            for nested in map.values() {
                collect_text_fields(nested, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_text_fields(item, out);
            }
        }
        _ => {}
    }
}

async fn lookup_pr(owner_repo: &str, branch: &str, cwd: &Path) -> Result<PrLookup, String> {
    let out = run_capture(
        "gh",
        &[
            "pr",
            "view",
            "-R",
            owner_repo,
            branch,
            "--json",
            "number,url",
        ],
        Some(cwd),
    )
    .await?;
    let value: Value = serde_json::from_str(&out.stdout).map_err(|err| err.to_string())?;
    Ok(PrLookup {
        number: value["number"].as_u64(),
        url: value["url"].as_str().map(str::to_string),
    })
}

fn parse_json_array(stdout: &str) -> Result<Vec<Value>, String> {
    serde_json::from_str(stdout).map_err(|err| format!("JSON parse failed: {err}"))
}

async fn upload_issue_image(
    owner_repo: &str,
    image: ClipboardIssueImage,
) -> Result<String, String> {
    let filename = safe_png_filename(&image.filename);
    let png_bytes = encode_png(image.rgba, image.width, image.height)?;
    let path = env::temp_dir().join(format!("repopilot-{filename}"));
    let gist_filename = path
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or(filename);
    fs::write(&path, png_bytes).map_err(|err| format!("Clipboard image write failed: {err}"))?;
    let path_string = path.display().to_string();
    let out = run_capture(
        "gh",
        &[
            "gist",
            "create",
            &path_string,
            "-d",
            &format!("RepoPilot issue image: {owner_repo}"),
        ],
        None,
    )
    .await;
    let _ = fs::remove_file(&path);
    let out = out?;
    let gist_url = first_http_url(&out.stdout).ok_or_else(|| "Gist URL missing".to_string())?;
    Ok(gist_raw_url(&gist_url, &gist_filename))
}

fn encode_png(rgba: Vec<u8>, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let expected = width as usize * height as usize * 4;
    if width == 0 || height == 0 || rgba.len() != expected {
        return Err("Clipboard image dimensions do not match RGBA data".to_string());
    }
    let buffer = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| "Clipboard image buffer is invalid".to_string())?;
    let mut bytes = Vec::new();
    buffer
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .map_err(|err| format!("PNG encode failed: {err}"))?;
    Ok(bytes)
}

fn safe_png_filename(input: &str) -> String {
    let stem = input
        .trim()
        .trim_end_matches(".png")
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect::<String>();
    let stem = stem
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let stem = if stem.is_empty() {
        "clipboard-image".to_string()
    } else {
        stem
    };
    format!("{stem}.png")
}

fn gist_raw_url(gist_url: &str, filename: &str) -> String {
    let parts: Vec<_> = gist_url.trim_end_matches('/').split('/').collect();
    if parts.len() >= 2 {
        let id = parts[parts.len() - 1];
        let owner = parts[parts.len() - 2];
        return format!("https://gist.githubusercontent.com/{owner}/{id}/raw/{filename}");
    }
    gist_url.to_string()
}

fn issue_number_from_url(url: &str) -> Result<u64, String> {
    url.trim_end_matches('/')
        .rsplit('/')
        .next()
        .and_then(|part| part.parse::<u64>().ok())
        .ok_or_else(|| format!("Could not parse issue number from {url}"))
}

fn canonical_repo_path(path: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(path);
    let canonical = fs::canonicalize(&path).map_err(|err| format!("Path not found: {err}"))?;
    if !canonical.join(".git").exists() {
        return Err(format!("{} is not a Git checkout", canonical.display()));
    }
    Ok(canonical)
}

fn validate_owner(owner: &str) -> Result<(), String> {
    if owner.is_empty()
        || owner
            .chars()
            .any(|ch| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
    {
        return Err("Owner may only contain letters, numbers, hyphen, and underscore".to_string());
    }
    Ok(())
}

fn validate_owner_repo(owner_repo: &str) -> Result<(), String> {
    let parts: Vec<_> = owner_repo.split('/').collect();
    if parts.len() != 2 || parts.iter().any(|part| part.is_empty()) {
        return Err("Repository must be owner/name".to_string());
    }
    for part in parts {
        if part
            .chars()
            .any(|ch| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.'))
        {
            return Err("Repository contains unsupported characters".to_string());
        }
    }
    Ok(())
}

fn validate_branch(branch: &str) -> Result<(), String> {
    if branch.contains("..")
        || branch.starts_with('/')
        || branch.ends_with('/')
        || branch.chars().any(char::is_whitespace)
    {
        return Err("Unsafe branch name".to_string());
    }
    Ok(())
}

fn validate_program(program: &str) -> Result<(), String> {
    match program {
        "gh" | "git" | "codex" | "bun" | "npm" | "pnpm" | "cargo" => Ok(()),
        _ => Err(format!("Program blocked: {program}")),
    }
}

fn resolve_program(program: &str) -> PathBuf {
    let path = Path::new(program);
    if path.components().count() > 1 || path.is_absolute() {
        return path.to_path_buf();
    }

    #[cfg(windows)]
    {
        if let Some(paths) = env::var_os("PATH") {
            for dir in env::split_paths(&paths) {
                for suffix in [".exe", ".cmd", ".bat", ""] {
                    let candidate = dir.join(format!("{program}{suffix}"));
                    if candidate.is_file() {
                        return candidate;
                    }
                }
            }
        }
    }

    #[cfg(not(windows))]
    {
        if let Some(paths) = env::var_os("PATH") {
            for dir in env::split_paths(&paths) {
                let candidate = dir.join(program);
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }

    path.to_path_buf()
}

fn remote_matches(origin: &str, https_url: &str, ssh_url: &str) -> bool {
    let normalized_origin = normalize_remote(origin);
    [https_url, ssh_url]
        .iter()
        .map(|url| normalize_remote(url))
        .any(|url| url == normalized_origin)
}

fn normalize_remote(url: &str) -> String {
    url.trim()
        .trim_end_matches(".git")
        .replace("git@github.com:", "https://github.com/")
        .to_ascii_lowercase()
}

fn slugify(title: &str) -> String {
    let slug = title
        .to_ascii_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect::<String>();
    slug.split('-')
        .filter(|part| !part.is_empty())
        .take(8)
        .collect::<Vec<_>>()
        .join("-")
}

fn short_title(title: &str) -> String {
    let mut text = title.trim().chars().take(72).collect::<String>();
    if text.is_empty() {
        text = "RepoPilot task".to_string();
    }
    text
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().to_string()
}

fn first_http_url(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|part| part.starts_with("http://") || part.starts_with("https://"))
        .map(|part| part.trim().to_string())
}

fn new_run_id(prefix: &str, number: u64) -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("{prefix}-{number}-{millis}")
}
