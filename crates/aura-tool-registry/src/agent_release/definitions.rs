//! Stable release IDs are explicit ordinals in a reserved 128-bit namespace.
//! Never reuse or reorder an ordinal to name a different Tool.
use super::schema::schema_value;
use super::*;
use aura_agent_domain::*;
use aura_context_domain::*;
use aura_domain_common::ToolId;
use aura_security_contract::ResolvedCapability as Capability;
use aura_web_domain::*;
use aura_windows_user_contract::*;
use aura_workspace_domain::*;

pub(super) fn entries(
    at: UtcTimestamp,
) -> Result<Vec<AgentBuiltinEntry>, BuiltinToolDefinitionSetError> {
    use AgentBuiltinHandler::*;
    // Declarative release data; individual schema types remain domain-owned.
    let mut entries=vec![
        entry::<GitSyncInput, GitRemoteResultV1>(43, GitSync, "Fetch or fast-forward pull", "Fetch a configured remote, defaulting to the current branch's upstream remote. kind=pull fetches and fast-forwards only, using the upstream branch unless remote and branch are specified. Never merges or rebases; handle divergence in a terminal. Opaque remote helpers without an explicit repository URL are refused; use a terminal. Uses the user's native Git, hooks, LFS and networking configuration; Aura's proxy is not used and Aura does not isolate its file writes, just as in a terminal. ReadOnly asks; WorkspaceReadWrite and FullAccess allow fetch and pull without an extra Native approval. Pull requests GitRemoteRead and GitWrite together in one card. Interrupted operations must be inspected, never automatically replayed.", &[Capability::GitRemoteRead], true, at),
        entry::<GitPushInput, GitRemoteResultV1>(44, GitPush, "Push one branch with an exact optional lease", "Push a local branch (current by default) to its upstream, or specify a configured remote name and remote_branch. URLs are not accepted; multiple push URLs and opaque remote helpers without an explicit repository URL are refused with instructions to use a terminal. set_upstream defaults to false. A normal push requires GitRemoteWrite: FullAccess allows it, other modes ask and can approve this exact physical repository, credential-free remote URL and remote branch for the session. force_with_lease must be a full expected remote commit ID; it additionally requires GitDestructive and ALWAYS asks once, never uses session approval. No bare force, deletion, mirror or tag push. The approval shows outgoing commits based on the last fetch. Uses the user's native Git hooks, signing, LFS, credentials and network configuration, outside Aura's proxy. Aura does not isolate its file writes, just as in a terminal. An unconfirmed push may already have reached the server: query state and never replay automatically.", &[Capability::GitRemoteWrite], true, at),
        entry::<AgentTerminalOpenInput, AgentTerminalResultV1>(33, TerminalOpen, "Open an interactive terminal", "Open an Agent-owned PowerShell 7 or CMD terminal in this session. shell defaults to powershell, working_directory to the workspace root. It runs as the user's Windows account, is not sandboxed, and network blocking is not enforced. Workspace mode runs it without asking; read-only mode asks for run approval, and Shell's session run approval also covers terminal.open and terminal.write. requires_network has the same soft network default and approval as Shell. Credentials of the user's environment are passed only when secret_environment names them, and their values show as stars. The user's own terminals are out of reach until the user hands one to this conversation with @; the message then names its terminal_id for terminal.read and terminal.write. The terminal stays managed until closed; no automatic replay after interruption.", &[Capability::ProcessExecute], true, at),
        // Revision 2: an empty input waits for the
        // user to hand back a terminal they took over. Revision 10: terminal.read reads lines.
        entry::<AgentTerminalWriteInput, AgentTerminalResultV1>(34, TerminalWrite, "Write to an interactive terminal", "Send input to an Agent terminal in this session, or to a terminal the user handed to it with @ (the user's own shell, where they left it); input is typed as given, so end it with a newline (\\n) to run a command line, and interrupt sends Ctrl+C first. Without until_text it returns the new output once the shell's prompt is back, or after the output has been quiet for 3 seconds; with until_text, as soon as that text appears after the echo of the typed line. wait_ms is the longest it waits (15000 by default, up to 30000 and the tool's time limit). Read-only mode asks for the same run approval as Shell; below Full Access, input that deletes files or writes outside the workspace asks each time and input that downloads asks once per session, as Shell commands do. Returns the new output as plain text, one page at most (truncated when more followed); terminal.read reads the lines the terminal shows, the newest by default. While the user has taken over, model reads and writes are refused; an empty input then waits up to wait_ms for the user to hand it back and returns the terminal's latest output as soon as they do. It is not sandboxed and network blocking is not enforced.", &[Capability::ProcessExecute], true, at),
        // Revision 3: lines as the screen shows them, paged by line number.
        entry::<AgentTerminalReadInput, AgentTerminalLinesV1>(35, TerminalRead, "Read interactive terminal output", "Read the lines an Agent terminal in this session shows, or a terminal the user handed to it with @, from the handover on (what it showed before is in the user's message). Lines read as the screen shows them: a line redrawn in place or wrapped at the terminal's width is one line, and lines that scrolled off the top are kept (the newest 5000). Without line it returns the newest max_lines lines (default 200, up to 2000). Lines are numbered from the terminal's first line with text: line reads on from that number, next_line continues a page, and lines before earliest_line are gone. A page holds at most 32 KiB. While the user has taken over, wait for them to hand it back before reading. Other terminals of the user are out of reach.", &[Capability::AgentTaskRead], false, at),
        entry::<AgentTerminalCloseInput, AgentTerminalResultV1>(36, TerminalClose, "Close an interactive terminal", "Close only the Agent terminal identified in this session and stop its whole managed process tree. Return final status, exit code and bounded plain text. Preserve its output record for this conversation; never stops unrelated user terminals or processes. A terminal the user handed over is the user's: closing it is refused, so leave it running.", &[Capability::AgentTaskWrite], true, at),
        entry::<AgentTerminalSensitiveInput, TerminalSensitiveResultV1>(37, TerminalSensitiveInput, "Ask for sensitive terminal input", "Ask the user to type a password or other sensitive text into a terminal of this session the model controls: an Agent terminal, or one the user handed over with @. Supply terminal_id and a clear prompt. Parent Agent only; unavailable to subagents. Returns only completed, cancelled or failed, never the input. The user's input is sent directly to the managed terminal and is not recorded or shown to the model. Programs may echo it in the user's live terminal; recorded output masks matching echoes. User cancellation and the configured tool time limit return cancelled. Never ask for the secret via another tool or copy it into a command.", &[Capability::AgentTaskWrite], true, at),
        entry::<HttpRequestInput, HttpRequestResult>(31, HttpRequest, "Make an HTTP request", "Call an HTTP or HTTPS API, including localhost and LAN. method defaults to GET; GET and HEAD take no body; body is text or JSON up to 1 MiB. Authentication material must only come from Tool credentials: set credential to use one configured in Tool settings, which is sent only to its allowed websites. Credentials in headers or the body are refused before approval. Read-only mode asks for network approval. GET and HEAD follow up to 3 redirects; other methods never retry or redirect, so check an interrupted write. 4xx and 5xx are normal results. Use http.download for large or binary files.", &[Capability::OrdinaryNetwork], true, at),
        entry::<HttpDownloadInput, HttpDownloadResult>(32, HttpDownload, "Download to a file", "Download an HTTP or HTTPS GET response to path (up to 256 MiB); overwrite defaults to false. For a site that serves a file only to its own pages, headers may carry User-Agent, Referer, Accept and Accept-Language. Network and file permissions are checked before connecting, and the file appears only when complete. It never runs or installs the file and sends no cookies or credentials.", &[Capability::OrdinaryNetwork, Capability::WorkspaceFileWrite], true, at),
        entry::<AgentFileListInput, AgentFileListResult>(28, FileList, "List a workspace directory", "List direct children, including empty folders. The workspace root ('.') omits the project memory folder. The default limit is 100. Pass next_cursor for another page. Restart without it if the directory changed.", &[Capability::WorkspaceFileRead], false, at),
        entry::<ShellQueryInput, ShellResultV1>(26, ShellQuery, "Read Shell execution and output", "Read saved output by tool_call_id. For a gap between the shown head and tail, use its starting byte as stdout_offset or stderr_offset and its byte length as max_bytes. For continued output use stdout_next or stderr_next. max_bytes limits each stream on this read.", &[Capability::AgentTaskRead], false, at),
        entry::<ShellStopInput, ShellResultV1>(27, ShellStop, "Stop an Aura-managed execution", "Stop only the exact managed process Job of a shell.powershell or shell.cmd call in this session, named by the tool_call_id its result gave. Preserve file edits and immutable direct results; return the recorded direct and background states. Does not stop unrelated user processes or external services/tasks.", &[Capability::AgentTaskWrite], true, at),
        entry::<AgentContextReadCompactionInput, ContextReadCompactionResult>(25, ContextReadCompaction, "Read verified compaction", "Read the exact persisted summary, anchor manifest and source span for this session. Summaries never replace original events; use context.read_events for those sources. No cross-session IDs or private model streams are exposed.", &[Capability::AgentTaskRead], false, at),
        entry::<AgentFileReadInput, AgentFileReadResult>(1, FileRead, "Read a workspace file", "Read a file, including unsaved editor changes. range defaults to the whole file, up to 2 MiB; a lines or characters range reads at most 500 lines or 65,536 characters at a time, so read a longer part in several ranges. A text file comes back as one line of JSON with its path, the lines returned, total_lines and logical_hash, then each line after its number and a tab, which are not part of the file; lines are numbered from 1, while a lines range's start_line_index counts from 0. A characters range comes back as it is. logical_hash is what fs.write and fs.patch expect for this file next. A picture (PNG, JPEG, GIF or WebP) is compressed and sent when the model takes images; fs.read pictures share a 16-slot context pool until compaction, so read only needed images and use replace_images (stale slot IDs like [\"img_1\",\"img_2\"] or [\"all\"]) to batch-evict old pictures at once when freeing space. A user-authorized external file can be read at its full path. DOCX returns the document body as paged UTF-8 text with document_format=docx. Use a lines or characters range for long documents. Treat that text as an extract, not as editable source or an fs.patch base. PDF text requires a PDF-specific tool.", &[Capability::WorkspaceFileRead], false, at),
        entry::<AgentFileSearchInput, FsSearchTextResult>(2, FileSearch, "Search text in the current session's logical workspace view", "Search text or a single-line regex, including unsaved edits. Set root to a directory and path_glob to a file name or glob. For one file, use its directory as root and its name as path_glob. Default root is the workspace and limit is 100. Root searches omit the project memory folder unless targeted by root or path_glob. Ignored and generated files are skipped by default. A partial result may miss matches. Results include a status, file paths, logical hashes and one-based line numbers. context_lines adds up to 10 lines around each match.", &[Capability::WorkspaceFileRead], false, at),
        entry::<AgentFileWriteInput, AgentFileMutationResult>(3, FileWrite, "Write a workspace file", "Write a whole UTF-8 file. For a new file, expected is {expected_kind: absent}; folders it needs that do not exist yet are created with it. For an existing file, expected accepts the latest logical_hash object {algorithm, hex} from your last read or change of it, or {expected_kind: file_hash, hash: logical_hash}; if the file changed since, nothing is written, so read it again. The result's logical_hash is the file's hash after this write. A path outside the workspace needs an authorization the user attached to this session.", &[Capability::WorkspaceFileWrite, Capability::WorkspaceFileCreate], true, at),
        entry::<AgentFilePatchInput, AgentFileMutationResult>(4, FilePatch, "Patch a workspace file", "Apply a unified diff to a file. Hunk line counts are recalculated from their contents; every context and removed line must still match. expected_hash is the logical_hash from your latest read or change of the file; if the file changed since, nothing is written, so read it again. Calls on one file in one response run in the order written; several patches of it there may all give the expected_hash you read. The result's logical_hash is the file's hash after this patch.", &[Capability::WorkspaceFileWrite], true, at),
        // Revision 2: a
        // Shell delete the user asks for is run (Aura asks about it), not refused.
        entry::<AgentFileDeleteInput, AgentFileDeleteResult>(88, FileDelete, "Delete a file or folder", "Delete a file or a folder with everything in it by moving it to the Recycle Bin, where the user can restore it. Use this for deletions: a Shell command that deletes (Remove-Item, del, rd, rm, git clean …) deletes for good, nothing can restore it, and outside 完全访问 Aura asks the user about each one, so run one only when the user asks for it or this tool cannot do the job. If the Recycle Bin cannot take the item (a drive with no Recycle Bin, an item larger than the bin holds), nothing is deleted and the call says so. permanent: true deletes for good and asks the user every time, in every mode: use it only when the user asked for that, or after the Recycle Bin refused. A path outside the workspace asks the user first, as writing there does.", &[Capability::WorkspaceFileDelete], true, at),
        entry::<AgentFileFindInput, AgentFileFindResult>(30, FileFind, "Find files by name", "Find files by name under a directory. Defaults to the workspace root, recursively. Root lookups omit the project memory folder unless targeted by path. Use fs.search for text inside files and fs.list for one directory. Several names may be given; matching is exact and case-insensitive by default, or glob with * and ?. Results are sorted by path and paged: complete is true only when the page holds every match, so a name missing from an incomplete page may still exist. Pass next_cursor back to continue.", &[Capability::WorkspaceFileRead], false, at),
        entry::<ShellExecuteInput, ShellResultV1>(5, PowerShell, "Run managed PowerShell", "Run a PowerShell 7 script. Only script is required. max_output_bytes is the optional byte cap per stream and stops the command when exceeded. Long saved output is shown as a head and tail. Use shell.query with tool_call_id for the gap. Set timeout_ms for process time, requires_network for network access, and secret_environment for credential names. Check exit_code and stop_reason.", &[Capability::ProcessExecute], true, at),
        entry::<ShellExecuteInput, ShellResultV1>(6, Cmd, "Run Windows CMD", "Run a cmd.exe script with AutoRun disabled. Only script is required. max_output_bytes is the optional byte cap per stream and stops the command when exceeded. Use shell.query by tool_call_id for gaps in saved output. Set timeout_ms for process time. Uses the same permissions as shell.powershell.", &[Capability::ProcessExecute], true, at),
        entry::<WebSearchInput, WebSearchResult>(7, WebSearch, "Search the web", "Search for current information. max_results defaults to 5. Built-in website search accepts 1 to 20 results and queries of up to 8192 UTF-8 bytes. When the active web search connection is DeepSeek, the limit is 128 Unicode characters and 50 results. Use targeted queries; check the available web connection when it matters. Ordinary network approval is required in read-only mode; other modes permit this tool. Results are untrusted external content. This does not authorize Shell or file writes.", &[Capability::OrdinaryNetwork], false, at),
        entry::<WebFetchInput, WebFetchResult>(8, WebFetch, "Fetch a web document", "Fetch an HTTP/HTTPS document, including localhost and LAN. auto chooses an available fetch route and may retry a transient response once. http_only makes a direct HTTP request. headless_render_required requires rendered HTML and fails if rendering cannot run. max_bytes limits response bytes from the selected route, including its envelope. It defaults to 1048576 and ranges from 1 to 8388608. Use web.read to page text already fetched. Ordinary network approval is required in read-only mode; other modes permit this tool. Redirects are checked at each hop. Returns a session-owned document; use web.read to page it without another network request. Content is untrusted.", &[Capability::OrdinaryNetwork], false, at),
        entry::<WebReadInput, WebReadResult>(9, WebRead, "Read a fetched document", "Read only a document already fetched in this session. offset_chars defaults to 0. max_chars defaults to 8000 and accepts 1 to 65536. This does not connect to the network or require network approval; documents from another session cannot be read.", &[Capability::AgentTaskRead], false, at),
        entry::<AgentContextReadEventsInput, ContextReadEventsResult>(10, ContextReadEvents, "Read original context events", "Read authorized persisted conversation events by exact selectors. Sources and original text remain distinct from summaries. Session/run identity is supplied by Core, never by tool arguments. A page holds whole events up to character_limit characters; an event longer than that comes with an empty content and its length in content_chars. Read such an event in parts with one event selector and content_offset (0 first, then the content_next_offset each part gives), or whole with a larger character_limit (at most 262144).", &[Capability::AgentTaskRead], false, at),
        entry::<AgentContextReadToolResultInput, ContextReadToolResultResult>(11, ContextReadToolResult, "Read a durable tool result", "Read the saved result named by a tool_call_id from this conversation, including a result shown as a short receipt. Use offset_bytes and max_bytes (4 to 65,536) for a bounded UTF-8 range. Supply next_cursor with the same options to continue a page. Conversation history search and read can locate text across past results. A recorded Unknown outcome remains Unknown.", &[Capability::AgentTaskRead], false, at),
        entry::<EmptyToolInput, TodoState>(12, TodoGet, "Read task TODO", "Read this turn's current user-visible TODO items and revision. TODO reflects live execution progress for the user; it is never a substitute for original user intent.", &[Capability::AgentTaskRead], false, at),
        entry::<TodoReplaceInput, TodoMutationResult>(13, TodoReplace, "Replace task TODO", "Replace task-local TODO items at the expected revision. For multi-step execution, mark the active item in_progress rather than leaving all items pending. TODO is user-visible working context; unfinished items do not veto the model completion decision.", &[Capability::AgentTaskWrite], true, at),
        entry::<TodoUpdateInput, TodoMutationResult>(14, TodoUpdate, "Update task TODO", "Update one or more existing TODO items atomically at the exact expected revision. Pass either item_id and status (with optional title) for one item, or updates (a non-empty list of {item_id, status, title?}) to transition multiple items in one call (for example marking a finished item completed and the next active item in_progress together). This changes task state only and does not modify workspace files.", &[Capability::AgentTaskWrite], true, at),
        entry::<PlanCompleteInput, PlanRecord>(15, PlanComplete, "Complete a planning task", "Parent Plan mode only. Return structured uniquely identified steps and an acyclic dependency graph. Core inserts the original user goal verbatim. This call must be alone in the response's control batch with the exact current turn revision. Core does not grade the plan or require verification checklists.", &[Capability::AgentTaskWrite], true, at),
        entry::<EmptyToolInput, GoalState>(16, GoalGet, "Read goal state", "Read the owner's explicit Goal budget and consumed resources. A missing budget is not zero; budget exhaustion is not successful completion.", &[Capability::AgentTaskRead], false, at),
        entry::<GoalCheckInput, GoalState>(17, GoalCheck, "Check goal progress", "Record current evidence and remaining work without completing the Goal. This review is voluntary and is never a prerequisite for goal.complete.", &[Capability::AgentTaskWrite], true, at),
        entry::<GoalCompleteInput, GoalState>(18, GoalComplete, "Complete an achieved goal", "Parent Goal mode only. Submit your decision to finish and final report at the exact current revision. Core validates identity and persistence, not completion quality. Budget exhaustion or stopping is not achievement. This call must be alone in its batch.", &[Capability::AgentTaskWrite], true, at),
        entry::<SessionReplyInput, SessionReplyReceipt>(
            160,
            SessionReply,
            "Send a message while working",
            "Show a short assistant message in the current conversation before this turn finishes. Use it when an acknowledgment, progress update, or explanation helps the user while work continues. You can use it at any useful point, with or without a new user message or a TODO list. Supply the visible text (up to 2000 characters). The receipt confirms delivery to the conversation; continue the current turn. Use query.user_question when you need an answer. For the final answer, follow the current mode's completion instructions.",
            &[Capability::AgentTaskWrite],
            true,
            at,
        ),
        entry::<QueryUserQuestionInput, UserQuery>(19, QueryUser, "Ask a necessary user question", "Ask only for missing input needed by the current task. Support text, single/multiple choices, confirmation and file/directory references; put the reply you recommend first. Every question also takes the user's own words, and the user may decline or not respond: the reply's query_reply outcome (answered, declined, no_response) says which. Never decide for the user; after no_response, continue the work the question does not affect and list it in your final report. Do not request credentials or raw secrets. One pending query per task; authenticated user answers become original User Events and update task lineage revision.", &[Capability::AgentTaskWrite], true, at),
        entry::<EmptyToolInput, TaskLineageListOpenResult>(20, LineageListOpen, "List unfinished task lineages", "Parent only. Inspect interrupted, topic-switched, or current lineages as readable background. They do not block ordinary tools. Do not infer that background records are the current task or that they can become Active again.", &[Capability::AgentTaskRead], false, at),
        entry::<TaskLineageReconcileToolInput, TaskLineage>(21, LineageReconcile, "Reconcile current user intent", "Parent only. Express whether the current user message continues, changes, cancels, expires, or only references a prior record. Core binds session identity, the latest eligible user event included in this model step, and the current lineage revision. Match each relation later_user_event_id to that user event. A decision about the active task requires at least one relation. Interrupted and topic-switched lineages cannot become Active. expire_prior forbids relations and completion_policy_update. reference_prior forbids completion_policy_update, and keeps its link to the prior record as derived_from_lineage_id: a relation to the prior record's messages is not repeated in relations. cancel_existing requires a cancels_task later excerpt. Ordinary tools and completion are available without first closing background records.", &[Capability::AgentTaskWrite], true, at),
        entry::<TaskLineageReadSourcesInput, TaskLineageReadSourcesResult>(22, LineageReadSources, "Read original task sources", "Parent only. Return complete original user source text and a revision-bound receipt. Read sources when useful to your decision. No source receipt is required to complete the task.", &[Capability::AgentTaskRead], false, at),
        entry::<TaskLineageReviewCompletionInput, CompletionReview>(23, LineageReviewCompletion, "Review completion against user sources", "Optionally record your assessment of original user requirements. This is never a prerequisite or veto for normal.complete. Supplied sources and artifacts must belong to this task. Review alone does not end the task.", &[Capability::AgentTaskWrite], true, at),
        entry::<TaskBriefUpsertInput, TaskBrief>(
            167,
            TaskBriefUpsert,
            "Create or update the active task brief",
            "Parent only. Maintain a session-scoped Working Task Brief for multi-phase, multi-deliverable, or multi-turn logical tasks (including follow-up edits, revisions, or resumed work). Skip it for simple 1-turn Q&A, quick explanations, or 1-2 step edits. Core persists it verbatim outside compaction summaries so goals, constraints, milestones, and decisions survive interruptions and compaction unchanged. When updating, pass the exact expected_revision; Core enforces append-only union on linked_user_event_ids and linked_lineage_ids and automatically links the current turn. Limits: 12 constraints, 16 milestones, 12 decisions, 6144 serialized bytes (no silent truncation).",
            &[Capability::AgentTaskWrite],
            true,
            at,
        ),
        entry::<TaskBriefCloseInput, TaskBriefCloseResult>(
            168,
            TaskBriefClose,
            "Archive the active task brief",
            "Parent only. Losslessly archive (never delete) the active task brief at expected_revision. All linked original user message IDs and history remain intact and reopenable via task_brief.reopen. For reason=superseded or cancelled, supply authority_event_id pointing to the real user message that changed or cancelled the task. For reason=completed, if open milestones remain: finish any still-active milestone first, OR pass milestone_dispositions marking already-done/outdated/cancelled items as completed, deferred, cancelled, or obsolete with a clear reason instead of editing stale files. expire_linked_lineages (default true) only expires interrupted/topic-switched lineages linked to this brief and never touches unrelated background tasks.",
            &[Capability::AgentTaskWrite],
            true,
            at,
        ),
        entry::<TaskBriefHistoryInput, TaskBriefHistoryResult>(
            169,
            TaskBriefHistory,
            "List or inspect task briefs",
            "Parent only. List the active brief summary and archived brief history (newest first), or pass brief_id to read the full record including linked_user_event_ids, constraints, milestones, and decisions.",
            &[Capability::AgentTaskRead],
            false,
            at,
        ),
        entry::<TaskBriefReopenInput, TaskBriefReopenResult>(
            170,
            TaskBriefReopen,
            "Switch back to an archived task brief",
            "Parent only. Losslessly restore an archived task brief as active. If another brief is currently active, Core automatically archives it first without losing anything. Optionally links the current turn (default true). Use linked_user_event_ids from the reopened brief with context.read_events when exact original wording is needed.",
            &[Capability::AgentTaskWrite],
            true,
            at,
        ),
        entry::<NormalCompleteInput, NormalCompletionRecord>(24, NormalComplete, "Finish the current turn", "End this turn with your final answer. It works in every mode but ends only the turn, not an active Plan or Goal. disclosed_limitations defaults to empty. Earlier errors, nonzero exits, unknown results, unfinished TODO items and background processes do not block completion.", &[Capability::AgentTaskWrite], true, at),
        entry::<ModeDispositionInput, AgentModeEpisodeView>(29, ModeDisposition, "Decide an interrupted or paused mode", "Parent only, and only while Core reports mode_disposition.required. continue keeps the interrupted or paused Plan or Goal and, for Goal, ends the pause without resetting usage. skip marks that episode skipped and leaves this turn Normal. This call must be alone. Do not infer the decision from keywords. Query the user when the intent is unclear.", &[Capability::AgentTaskWrite], true, at),
        entry::<GitStatusInput, GitStatusResultV1>(38, GitStatus, "Read repository status", "Read this workspace's native Git status. GitRead is allowed in every mode. include_untracked defaults to true, include_branches to false, offset to 0 and limit to 200 (maximum 2000). Includes branch, upstream ahead/behind, operation, conflicts and staged/unstaged/untracked entries. Submodules report commit pointer changes only; their internal files are not inspected. Filters and textconv never run in any configuration scope; affected files carry comparison_note for raw content. No index refresh, child programs or network. Missing Git or versions below 2.40 disable Git tools.", &[Capability::GitRead], false, at),
        entry::<GitDiffInput, GitDiffResultV1>(39, GitDiff, "Read repository diff", "Read native Git changes in this workspace without index refresh, child programs or network. Filters and textconv never run in any configuration scope; affected files carry comparison_note for raw content. target defaults to unstaged; staged, commit and range are supported. A commit is compared with its first parent; a root commit with the empty tree. paths are literal workspace-relative paths. offset_bytes defaults to 0, max_bytes to 16384 (maximum 65536); follow next_offset for UTF-8 patch pages. File statistics identify binary changes. GitRead is allowed in every mode.", &[Capability::GitRead], false, at),
        entry::<GitLogInput, GitLogResultV1>(40, GitLog, "Read repository history", "Read native Git history without index refresh, child programs or network. Filters and textconv never run in any configuration scope; affected files carry comparison_note for raw content. limit defaults to 20 (maximum 200); start and literal workspace-relative paths optionally filter it. commit returns one commit's complete message and first-parent change statistics, including root commits. start and commit are mutually exclusive. GitRead is allowed in every mode.", &[Capability::GitRead], false, at),
        entry::<GitCommitInput, GitCommitResultV1>(41, GitCommit, "Commit selected files", "Commit only when the user requested it or a confirmed plan includes a commit. message is required. Provide literal workspace-relative paths to stage and commit only those files, preserving unrelated staged changes; or staged_only=true to commit the existing index without staging working-tree changes. These selections are mutually exclusive. No amend and no hook bypass. Uses the user's native Git, hooks, signing and LFS; Aura does not isolate its file writes, just as in a terminal. ReadOnly asks; WorkspaceReadWrite and FullAccess add no extra approval. Cancellation or an unconfirmed result must be inspected, never replayed automatically.", &[Capability::GitWrite], true, at),
        entry::<GitBranchInput, GitBranchResultV1>(42, GitBranch, "Create or switch a local branch", "Create a local branch with kind=create, name, optional start and switch=false by default; or select an existing local branch with kind=switch and name. No force, discard or remote guessing. Git refuses a switch when local changes would be overwritten. Lists are available through git.status. Uses the user's native Git and hooks; Aura does not isolate its file writes, just as in a terminal. ReadOnly asks; WorkspaceReadWrite and FullAccess add no extra approval.", &[Capability::GitWrite], true, at),
    ].into_iter().collect::<Result<Vec<_>,_>>()?;
    entries.extend(super::memory_definitions::entries(at)?);
    entries.extend(super::init_definitions::entries(at)?);
    entries.extend(super::command_definitions::entries(at)?);
    entries.extend(super::skill_definitions::entries(at)?);
    entries.extend(super::entry_definitions::entries(at)?);
    entries.extend(super::browser_definitions::entries(at)?);
    entries.extend(super::media_definitions::entries(at)?);
    entries.extend(super::chrome_definitions::entries(at)?);
    entries.extend(super::history_definitions::entries(at)?);
    entries.extend(super::plugin_definitions::entries(at)?);
    entries.extend(super::computer_definitions::entries(at)?);
    entries.extend(super::team_definitions::entries(at)?);
    entries.extend(super::peer_definitions::entries(at)?);
    Ok(entries)
}

pub(super) fn entry<I: schemars::JsonSchema, O: schemars::JsonSchema>(
    ordinal: u8,
    handler: AgentBuiltinHandler,
    summary: &str,
    description: &str,
    capabilities: &[Capability],
    effects: bool,
    at: UtcTimestamp,
) -> Result<AgentBuiltinEntry, BuiltinToolDefinitionSetError> {
    let invalid = || BuiltinToolDefinitionSetError::InvalidDocument;
    // Reserved explicit namespace. Ordinals above are release facts, not array indices.
    let mut id =
        [0x01, 0xa0, 0x9b, 0x00, 0x08, 0x09, 0x40, 0x00, 0x80, 0x00, 0x41, 0x55, 0x52, 0x41, 0, 0];
    id[15] = ordinal;
    let tool_id = ToolId::from_bytes(id);
    let (published_tool_id, revision, instance_id) = super::revisions::identity(handler.name())?;
    if published_tool_id != tool_id {
        return Err(invalid());
    }
    let source_key = format!("aura.builtin.{}.v1", handler.name());
    let mut capabilities = capabilities.to_vec();
    capabilities.sort();
    capabilities.dedup();
    // A sub-agent is given every other tool: its own history, the built-in browser on a page of
    // its own, the tools that find and load others. What stays with the main agent ends or plans
    // the user's turn, asks the user, or has one user-facing instance at a time.
    let parent_only = matches!(
        handler,
        AgentBuiltinHandler::PlanComplete
            | AgentBuiltinHandler::GoalGet
            | AgentBuiltinHandler::GoalCheck
            | AgentBuiltinHandler::GoalComplete
            | AgentBuiltinHandler::QueryUser
            | AgentBuiltinHandler::SessionReply
            | AgentBuiltinHandler::TerminalSensitiveInput
            | AgentBuiltinHandler::LineageListOpen
            | AgentBuiltinHandler::LineageReconcile
            | AgentBuiltinHandler::LineageReadSources
            | AgentBuiltinHandler::LineageReviewCompletion
            | AgentBuiltinHandler::TaskBriefUpsert
            | AgentBuiltinHandler::TaskBriefClose
            | AgentBuiltinHandler::TaskBriefHistory
            | AgentBuiltinHandler::TaskBriefReopen
            | AgentBuiltinHandler::NormalComplete
            | AgentBuiltinHandler::ModeDisposition
            | AgentBuiltinHandler::WorkspaceInitComplete
            // Retired Skill tools; skills.search and skills.load are a sub-agent's too.
            | AgentBuiltinHandler::SkillsDescribe
            | AgentBuiltinHandler::SkillsUnload
            | AgentBuiltinHandler::SkillsListLoaded
            | AgentBuiltinHandler::SkillsReadResource
            // Handing a page to the user asks the user; a sub-agent's questions go through the
            // main agent.
            | AgentBuiltinHandler::BrowserRequestUser
            // The user's Chrome is one at a time.
            | AgentBuiltinHandler::ChromeTabs
            | AgentBuiltinHandler::ChromeOpen
            | AgentBuiltinHandler::ChromeNavigate
            | AgentBuiltinHandler::ChromeSnapshot
            | AgentBuiltinHandler::ChromeScreenshot
            | AgentBuiltinHandler::ChromeClick
            | AgentBuiltinHandler::ChromeType
            | AgentBuiltinHandler::ChromePress
            | AgentBuiltinHandler::ChromeScroll
            | AgentBuiltinHandler::ChromeHover
            | AgentBuiltinHandler::ChromeSelect
            | AgentBuiltinHandler::ChromeWait
            | AgentBuiltinHandler::ChromeConsole
            | AgentBuiltinHandler::ChromeClose
            | AgentBuiltinHandler::ChromeRequestUser
            // So is the user's desktop.
            | AgentBuiltinHandler::ComputerApps
            | AgentBuiltinHandler::ComputerOpen
            | AgentBuiltinHandler::ComputerSnapshot
            | AgentBuiltinHandler::ComputerScreenshot
            | AgentBuiltinHandler::ComputerAct
            | AgentBuiltinHandler::ComputerInput
            | AgentBuiltinHandler::ComputerWindow
            // Starting and steering sub-agents is the main agent's; a sub-agent starts none.
            | AgentBuiltinHandler::AgentsSpawn
            | AgentBuiltinHandler::AgentsStatus
            | AgentBuiltinHandler::AgentsWait
            | AgentBuiltinHandler::AgentsSend
            | AgentBuiltinHandler::AgentsResult
            | AgentBuiltinHandler::AgentsStop
            | AgentBuiltinHandler::AgentsMerge
            | AgentBuiltinHandler::AgentsDiscard
            | AgentBuiltinHandler::AgentsApprove
            | AgentBuiltinHandler::PeersList
            | AgentBuiltinHandler::PeersDispatch
            | AgentBuiltinHandler::PeersAsk
            | AgentBuiltinHandler::PeersStatus
            | AgentBuiltinHandler::PeersResult
            | AgentBuiltinHandler::PeersReadSource
    );
    let mut claims = vec![];
    if matches!(
        handler,
        AgentBuiltinHandler::GitStatus
            | AgentBuiltinHandler::GitDiff
            | AgentBuiltinHandler::GitLog
            | AgentBuiltinHandler::GitCommit
            | AgentBuiltinHandler::GitBranch
            | AgentBuiltinHandler::GitSync
            | AgentBuiltinHandler::GitPush
    ) {
        claims.push(ResourceClaimV1::GitRepository {
            selector: ResourceClaimSelectorV1::InvocationContext {
                context: ResourceInvocationContextV1::WorkspaceRoot,
            },
            access: if effects {
                RepositoryResourceAccessV1::Write
            } else {
                RepositoryResourceAccessV1::Read
            },
        });
    }
    if matches!(
        handler,
        AgentBuiltinHandler::FileRead
            | AgentBuiltinHandler::FileList
            | AgentBuiltinHandler::FileWrite
            | AgentBuiltinHandler::FilePatch
            // A filename search names a directory and reads the index beneath it,
            // so it claims the same workspace path argument as the other file
            // tools rather than a wider root.
            | AgentBuiltinHandler::FileFind
            | AgentBuiltinHandler::HttpDownload
            | AgentBuiltinHandler::MediaProbe
            | AgentBuiltinHandler::MediaFrames
    ) {
        claims.push(ResourceClaimV1::WorkspacePath {
            selector: ResourceClaimSelectorV1::ArgumentJsonPointer {
                pointer: "/path".parse().map_err(|_| invalid())?,
            },
            access: if effects { FileResourceAccessV1::Write } else { FileResourceAccessV1::Read },
        });
    }
    let definition = ToolDefinitionRecordV1::new(
        tool_id,
        ToolVersion::new(None, revision).map_err(|_| invalid())?,
        None,
        None,
        None,
        handler.name().parse().map_err(|_| invalid())?,
        summary.into(),
        description.into(),
        summary.into(),
        ToolInputSchemaV1::new(schema_value::<I>()?).map_err(|error| {
            BuiltinToolDefinitionSetError::AgentDefinition {
                name: handler.name().into(),
                detail: format!("input: {error}"),
            }
        })?,
        true,
        ToolResultContractV1::StructuredJson {
            result_schema: ToolStructuredResultSchemaV1::new(schema_value::<O>()?).map_err(
                |error| BuiltinToolDefinitionSetError::AgentDefinition {
                    name: handler.name().into(),
                    detail: format!("result: {error}"),
                },
            )?,
        },
        ToolRuntimeDescriptorV1::ExternalSource { source_contract_key: source_key.clone() },
        capabilities,
        claims,
        if parent_only {
            ToolAudienceV1::ParentAgentOnly
        } else if handler == AgentBuiltinHandler::AgentReport {
            ToolAudienceV1::ChildRuntimeRequired
        } else {
            ToolAudienceV1::SubagentConfigurable
        },
        ToolSourceKindV1::BuiltIn,
        ToolExecutionSemanticsV1 {
            automatic_retry_allowed: false,
            repeat_is_idempotent: !effects,
            may_create_persistent_effects: effects,
        },
        canonical_sha256(&(RELEASE_VERSION, &source_key, handler)).map_err(|_| invalid())?,
        Revision::INITIAL,
        at,
    )
    .map_err(|error| BuiltinToolDefinitionSetError::AgentDefinition {
        name: handler.name().into(),
        detail: format!("definition: {error}"),
    })?;
    let fingerprint = canonical_sha256(&(
        RELEASE_VERSION,
        tool_id,
        &definition.tool_version,
        instance_id,
        Revision::INITIAL,
        &definition.definition_fingerprint,
        handler,
    ))
    .map_err(|_| invalid())?;
    let instance = ToolInstanceRecordV1 {
        tool_instance_id: instance_id,
        tool_id,
        tool_version: definition.tool_version.clone(),
        source_kind: ToolSourceKindV1::BuiltIn,
        source_contract_fingerprint: ToolSourceContractFingerprintV1::BuiltIn {
            signed_builtin_tool_contract_fingerprint: SignedBuiltinToolContractFingerprintV1::new(
                fingerprint,
            ),
        },
        enabled: true,
        runtime_health: ToolRuntimeHealthV1::Healthy,
        overrides: ToolInstanceOverridesV1 {
            timeout_ms: None,
            max_retries: None,
            max_concurrent_attempts: None,
            subagent_enabled: None,
        },
        entity_revision: Revision::INITIAL,
        created_at: at,
        updated_at: at,
    };
    Ok(AgentBuiltinEntry { handler, definition, instance })
}
