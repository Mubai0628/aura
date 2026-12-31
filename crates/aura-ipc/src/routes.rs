//! Authoritative route inventory. Main and Preload bindings are generated from
//! these declarations; authentication and domain authorization remain separate.
use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteOwner {
    Runtime,
    Workspace,
    Security,
    Model,
    Tool,
    Agent,
    Git,
    Package,
    Memory,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteSurface {
    Main,
    Core,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteAuth {
    AuthenticatedMain,
    SecretInput,
    TrustedRenderer,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteIdempotency {
    ReadOnly,
    CommandInvocation,
    DomainRequest,
    /// Ordered interactive input has effects, cannot be automatically replayed,
    /// and has no settled CommandInvocation result to retain or query.
    TransientInput,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteCancellation {
    None,
    RequestLedger,
    DomainOperation,
}

#[derive(Clone, Debug, Serialize)]
pub struct RouteDescriptor {
    pub method: &'static str,
    pub owner: RouteOwner,
    pub surface: RouteSurface,
    pub auth: RouteAuth,
    pub request_type: &'static str,
    pub response_type: &'static str,
    pub idempotency: RouteIdempotency,
    pub cancellation: RouteCancellation,
    pub test_only: bool,
}

macro_rules! route {
    ($method:literal,$owner:ident,$surface:ident,$auth:ident,$request:literal,$response:literal,$idempotency:ident,$cancel:ident) => {
        RouteDescriptor {
            method: $method,
            owner: RouteOwner::$owner,
            surface: RouteSurface::$surface,
            auth: RouteAuth::$auth,
            request_type: $request,
            response_type: $response,
            idempotency: RouteIdempotency::$idempotency,
            cancellation: RouteCancellation::$cancel,
            test_only: false,
        }
    };
}
mod agent;
mod agent_hooks;
mod agent_mcp;
mod agent_plugin_session;
mod agent_plugins;
mod agent_skills;
mod agent_team_settings;
mod agent_worktrees;
mod browser;
mod chrome;
mod computer;
mod git;
mod media;
mod memory;
mod memory_canvas;
mod memory_embedding;
mod model;
mod package;
mod runtime;
mod security;
mod storage;
mod terminal;
mod terminal_input;
mod tool;
mod ui;
mod workspace;

pub fn registry() -> impl Iterator<Item = &'static RouteDescriptor> {
    workspace::ROUTES
        .iter()
        .chain(security::ROUTES)
        .chain(model::ROUTES)
        .chain(agent::ROUTES)
        .chain(agent_hooks::ROUTES)
        .chain(agent_mcp::ROUTES)
        .chain(agent_plugins::ROUTES)
        .chain(agent_plugin_session::ROUTES)
        .chain(agent_skills::ROUTES)
        .chain(agent_worktrees::ROUTES)
        .chain(agent_team_settings::ROUTES)
        .chain(git::ROUTES)
        .chain(package::ROUTES)
        .chain(memory::ROUTES)
        .chain(memory_embedding::ROUTES)
        .chain(memory_canvas::ROUTES)
        .chain(tool::ROUTES)
        .chain(runtime::ROUTES)
        .chain(terminal::ROUTES)
        .chain(terminal_input::ROUTES)
        .chain(ui::ROUTES)
        .chain(browser::ROUTES)
        .chain(chrome::ROUTES)
        .chain(computer::ROUTES)
        .chain(media::ROUTES)
        .chain(storage::ROUTES)
}
#[cfg(feature = "memory-test-profile")]
pub fn isolated_memory_embed() -> Option<&'static RouteDescriptor> {
    #[cfg(not(any(test, feature = "test-hooks")))]
    return Some(&RouteDescriptor {
        method: "memory.test.embed",
        owner: RouteOwner::Memory,
        surface: RouteSurface::Core,
        auth: RouteAuth::AuthenticatedMain,
        request_type: "MemoryTestEmbedRequest",
        response_type: "MemoryTestEmbedResponse",
        idempotency: RouteIdempotency::TransientInput,
        cancellation: RouteCancellation::None,
        test_only: true,
    });
    #[cfg(any(test, feature = "test-hooks"))]
    None
}

#[cfg(feature = "memory-test-profile")]
pub fn isolated_memory_association() -> Option<&'static RouteDescriptor> {
    isolated_memory_embed()?;
    Some(&RouteDescriptor {
        method: "memory.test.association.encode",
        owner: RouteOwner::Memory,
        surface: RouteSurface::Core,
        auth: RouteAuth::AuthenticatedMain,
        request_type: "MemoryTestAssociationRequest",
        response_type: "MemoryTestAssociationRecording",
        idempotency: RouteIdempotency::TransientInput,
        cancellation: RouteCancellation::None,
        test_only: true,
    })
}

pub fn core_route(method: &str) -> Option<&'static RouteDescriptor> {
    #[cfg(feature = "memory-test-profile")]
    if let Some(route) = isolated_memory_association().filter(|route| route.method == method) {
        return Some(route);
    }
    #[cfg(feature = "memory-test-profile")]
    if let Some(route) = isolated_memory_embed().filter(|route| route.method == method) {
        return Some(route);
    }
    registry().find(|route| route.surface == RouteSurface::Core && route.method == method)
}
pub fn owned_by(method: &str, owner: RouteOwner) -> bool {
    core_route(method).is_some_and(|route| route.owner == owner)
}
pub fn side_effecting(method: &str) -> bool {
    core_route(method).is_some_and(|route| route.idempotency != RouteIdempotency::ReadOnly)
}
pub fn records_command_outcome(method: &str) -> bool {
    core_route(method).is_some_and(|route| {
        matches!(
            route.idempotency,
            RouteIdempotency::CommandInvocation | RouteIdempotency::DomainRequest
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn canvas_place_replaces_pin_on_both_memory_surfaces() {
        let routes: Vec<_> =
            registry().filter(|route| route.method == "memory.canvas.place").collect();
        assert_eq!(routes.len(), 2);
        for (route, surface) in routes.into_iter().zip([RouteSurface::Main, RouteSurface::Core]) {
            assert_eq!(route.surface, surface);
            assert_eq!(route.request_type, "GraphPlaceRequest");
            assert_eq!(route.response_type, "GraphPlaceResult");
            assert_eq!(route.owner, RouteOwner::Memory);
        }
        assert!(!registry().any(|route| route.method == "memory.canvas.pin"));
    }

    #[test]
    fn unit_test_hooks_do_not_expose_calibration_capture() {
        for method in ["memory.test.embed", "memory.test.association.encode"] {
            assert!(core_route(method).is_none());
            assert!(!registry().any(|route| route.method == method));
        }
    }

    #[test]
    fn l03_b0_terminal_keys_remain_authenticated_effects_without_command_history() {
        let route = core_route("terminal.user.write").expect("terminal input route");
        assert_eq!(route.auth, RouteAuth::AuthenticatedMain);
        assert!(side_effecting(route.method));
        assert_eq!(route.idempotency, RouteIdempotency::TransientInput);
        assert_eq!(route.cancellation, RouteCancellation::None);
        assert!(!records_command_outcome(route.method));
        assert!(records_command_outcome("terminal.user.close"));
        let transient: BTreeSet<_> = registry()
            .filter(|route| route.idempotency == RouteIdempotency::TransientInput)
            .map(|route| (format!("{:?}", route.surface), route.method))
            .collect();
        // The waiting question's touch is the other interactive input.
        assert_eq!(
            transient,
            [
                ("Main".into(), "terminal.user.write"),
                ("Core".into(), "terminal.user.write"),
                ("Main".into(), "agent.query.touch"),
                ("Core".into(), "agent.query.touch"),
                ("Main".into(), "agent.wait.activity"),
                ("Core".into(), "agent.wait.activity"),
                // Main is quitting, so the Store may record a normal exit.
                ("Core".into(), "runtime.prepare_exit"),
                ("Core".into(), "runtime.installer_exit"),
                // The browser host's answer to one command: it completes Core's wait and is
                // never replayed; the command it answers is the tool call's own record.
                ("Core".into(), "browser.host.result"),
                ("Core".into(), "media.host.result"),
                // A problem Main saw in a plugin's panel, kept in the plugin's log.
                ("Core".into(), "agent.plugin_session.log"),
                // A plugin's notice or status entry, checked before Main shows it once.
                ("Core".into(), "agent.plugin_session.notify"),
                ("Core".into(), "agent.plugin_session.status"),
            ]
            .into_iter()
            .collect()
        );
    }

    /// The audited renderer-reachable inventory, per module.
    ///
    /// Main is the surface the versioned, whitelisted preload bridge binds, so an
    /// entry here is reachable from the renderer. These numbers were audited
    /// against the declarations, against the generated
    /// `resources/ipc/routes.v1.json` (301 entries = this registry minus the single
    /// test-only driver route) and against the generated preload bindings.
    const MAIN_PER_MODULE: [(&str, usize); 26] = [
        // `agent.attachments.text` (ReadOnly, both surfaces), the preload's
        // `readAttachmentText`: the text of a text file one of the conversation's messages
        // carried, found by its artifact in that session. Where an outside attachment is now
        // (`agent.attachments.locate`) stays Core-only; the renderer never learns the place.
        ("media", 1),
        // Settings → 高级功能: read and save the browser settings (ReadOnly and
        // CommandInvocation, both surfaces). They open no page; a model cannot reach them.
        // And read a screenshot of the conversation's own browser calls.
        ("browser", 3),
        // Settings → 高级功能 → Chrome: status, the switch, a pairing code, forgetting the
        // paired extension, opening the extension's folder (Main only), and stopping everything
        // Chrome does for Aura; a conversation's shared tabs and the user's "done" for a tab
        // handed to them; the user's tabs for the composer's 「@」 (titles and addresses only) and
        // the one picked there, shared with the conversation and read once for the message
        // (`chrome.tabs.list` ReadOnly, `chrome.tabs.hand_over` CommandInvocation). A model
        // reaches none of them.
        ("chrome", 10),
        // Settings → 高级功能: read and save the settings, the programs for the composer's 「@」 and
        // their icons, a conversation's programs under control, the user's Stop and giving the
        // desktop back after a takeover, and the approval card's 总是允许 (ReadOnly and
        // CommandInvocation, both surfaces). None of them acts on the desktop or reaches a model.
        ("computer", 8),
        // Settings → 记忆: includes `memory.vault.timeline` and `memory.vault.read_many`
        // (ReadOnly; TrustedRenderer on Main, AuthenticatedMain on Core), which the timeline view
        // reads. Neither writes a Vault or reaches a model.
        ("memory", 34),
        ("memory_embedding", 5),
        ("memory_canvas", 12),
        // desktop-only user terminals: explicit Main/Core binding, no model authority. The user's
        // 「@」 on one (`terminal.user.hand_over`, CommandInvocation) gives it to the conversation's
        // model until the user takes it back.
        ("terminal", 8),
        // `session.archive`, `.restore`, `.delete` (Main and Core) and the Main-only
        // `workspace.delete`, which issues the removal confirmation the user gave.
        ("workspace", 33),
        // B1: two read-only Core bridges plus the fixed official installation URL.
        ("git", 3),
        // The tool-package page. Imports take no path from the renderer: Main shows
        // its own dialog and sends Core the chosen path on the authenticated surface.
        ("package", 14),
        // 26 after `security.native_session_consent.list` and `.revoke`: the reusable
        // Native session consent is the one authorization that outlives its Operation,
        // so it has its own renderer-reachable read and withdrawal. Both are
        // `TrustedRenderer` on Main and `AuthenticatedMain` on Core, and both are
        // reachable from the preload as `listNativeSessionConsents` /
        // `revokeNativeSessionConsent`.
        // Adds `security.memory_session_consent.list` and `.revoke`: a ReadOnly
        // session's "allow for this session" on one memory Vault, listed and withdrawn
        // like the file approval. `TrustedRenderer` on Main, `AuthenticatedMain` on Core,
        // reached through the validated P04 transport as `listMemorySessionConsents` /
        // `revokeMemorySessionConsent`.
        ("security", 32),
        // Adds `models.provider.set_connections` (CommandInvocation, both surfaces), the
        // preload's `setModelProviderConnections`: a provider's default and backup connections,
        // saved at the revision the settings page showed, like `models.provider.rename`.
        // Adds `models.credential_cleanup.retry` (CommandInvocation, both surfaces), the preload's
        // `retryModelCredentialCleanup`: the 重试 on a deletion's cleanup notice. It takes no ids
        // and no secret, and deletes only credentials whose settings are already deleted.
        // Adds `models.profile.catalog_entries` (ReadOnly, both surfaces), the preload's
        // `getModelProfileCatalogEntries`: the catalog entries a model's name matches, which
        // the model settings offer to link it to. It reads the catalog and the model settings
        // only, and holds no secret.
        // Adds `models.provider.set_upload_limit` (CommandInvocation, both surfaces), the
        // preload's `setModelProviderUploadLimit`: persists a provider's independent per-minute
        // upload ceiling (MiB / 60s, default 128) at the expected models revision.
        ("model", 38),
        // Adds the read-only activity query on both audited surfaces.
        // It is in generated MAIN_ROUTES; Core retains authentication. The model
        // reaches it through Core tools without extending the fixed UI bridge.
        // Adds the local proxy handshake. It is TrustedRenderer on Main and
        // AuthenticatedMain on Core, ReadOnly, and reaches the preload as
        // `testAgentNetworkProxy`. It dials loopback only and starts no tool.
        // Adds the read-only `agent.commands.catalog` (`TrustedRenderer` on Main,
        // `AuthenticatedMain` on Core) as the preload's `listCommands`. It reads command
        // definitions only; running a command uses the existing routes. `agent.init.start`
        // (CommandInvocation) is the preload's `startWorkspaceInit`: `/init` starts a task
        // whose file write is approved like any other. Settings → 命令 adds
        // `agent.commands.set_enabled` and `.delete` (CommandInvocation, both surfaces; delete
        // removes only the user's own commands at a revision) and the Main-only
        // `agent.commands.open_directory`, which opens a folder named by Core's catalog.
        // Adds two Main-only routes (CommandInvocation): `agent.files.open_outside` opens
        // a workspace file with its default application (never a program or a script) or in the
        // file manager, and `agent.links.open` an http(s) page in the default browser. It also
        // adds the Main-only `agent.clipboard.write`: text the user copies goes to the clipboard
        // through Main, which refuses the browser's clipboard permissions to every page. It also
        // adds `agent.session.branch` (CommandInvocation, both surfaces): a new conversation
        // from one finished turn, carrying no operations, approvals or grants. It also adds
        // `agent.query.touch` (TransientInput, both surfaces): the user touched the waiting
        // question, so its countdown starts again; it is the preload's `touchAgentQuery`.
        // Adds the read-only `agent.sessions.activity` (both surfaces): which
        // conversations have a turn running or waiting for the user, for the sidebar; it is the
        // preload's `readAgentSessionsActivity`. It also adds `agent.compaction.start`
        // (CommandInvocation, both surfaces), the preload's `startAgentCompaction`: `/compact`
        // while nothing runs starts a one-off task, as `/init` does, that compacts the
        // conversation first; it carries a note and no tool or approval of its own. Adds
        // `agent.workspace.rebuild_index` (CommandInvocation, both surfaces), the preload's
        // `rebuildWorkspaceIndex`: a workspace's file index walked again after it failed. Adds
        // `agent.continue` (CommandInvocation, both surfaces), the preload's `continueAgent`:
        // the user's 继续 for a turn a restart cut off. Adds the read-only `agent.team.list`
        // (both surfaces), the preload's `listAgentTeam`: the sub-agents a conversation started,
        // their state and the approvals they wait for. Adds `agent.team.stop`
        // (CommandInvocation, both surfaces), the preload's `stopAgentTeamMember`: the user stops
        // one of them from the 多 Agent page. Adds `agent.wait.activity` (TransientInput, both
        // surfaces), the preload's `updateAgentWait`: the window reports activity during a wait,
        // which neither runs a tool nor reaches a model.
        ("agent", 48),
        // Worktrees: what one changed (ReadOnly), where new ones go and choosing that folder
        // (ReadOnly and CommandInvocation), all on both surfaces; the preload's
        // `readAgentTeamChanges`, `readWorktreeLocation` and `setWorktreeLocation`. Main's own
        // folder dialog for the location (Main only), `selectWorktreeLocation`. Only sub-agents
        // work in worktrees, which the main agent's tools merge and discard, approved by the user.
        // Adds the Main-only `agent.team.worktree.open` (CommandInvocation), the preload's
        // `openAgentTeamWorktree`: the window names a sub-agent, Core names its worktree's folder
        // on the Core-only `agent.team.worktree.folder`, only while it is in use, and Main opens
        // that folder in the file manager, never a file or a program.
        ("agent_worktrees", 5),
        // The sub-agents' limits under 设置 → 智能能力 → 多 Agent: read (ReadOnly) and saved over
        // their revision (CommandInvocation), both surfaces; the preload's
        // `readAgentTeamSettings` and `setAgentTeamSettings`. Adds `agent.team.allowance.revoke`
        // (CommandInvocation, both surfaces), the preload's `revokeAgentTeamAllowance`: the user
        // takes back one thing a sub-agent's commands could do without asking; it never grants.
        // Session agents add, both surfaces: the collaboration graph (`readAgentGraph` ReadOnly,
        // `mutateAgentGraph` CommandInvocation), the peer mailbox (`readPeerMailbox`,
        // `managePeerMailbox`), the session's agent policy (`readSessionAgentPolicy`,
        // `setSessionAgentPolicy`) and the agent profile (`readAgentProfile`, `setAgentProfile`,
        // and `previewAgentProfile`, CommandInvocation). None of them dispatches work or reaches
        // a model.
        ("agent_team_settings", 12),
        // Adds Settings → Hook in its own module: list, preview and invocation records
        // (ReadOnly), trust, untrust, enable, remove and reorder (CommandInvocation, both
        // surfaces), and the Main-only folder picker. None of them runs a Hook; trust is
        // given only at the fingerprint the user previewed.
        ("agent_hooks", 9),
        // Settings → MCP: list, preview and describe (ReadOnly); save, trust, untrust,
        // enable, remove and refresh (CommandInvocation; refresh starts the server to list its
        // tools); B5 adds setting a server's secret on the single-use `SecretInput` channel and
        // OAuth sign-in and sign-out (Main opens the sign-in address in the browser itself).
        // Adds putting a plugin server's own configuration back (CommandInvocation, both
        // surfaces), the preload's `restoreMcpPluginDefault`. None of them calls a server's tool.
        // Adds `agent.mcp.resources` (ReadOnly, both surfaces), the preload's `listMcpResources`:
        // a conversation's "@" list of the resources of its trusted, enabled and ready servers,
        // read through that conversation's own instances (started as a tool call would).
        ("agent_mcp", 14),
        // Settings → Skill: list and preview (ReadOnly); trust, untrust, enable, import and
        // remove (CommandInvocation; import copies a folder into Aura's own, remove deletes only
        // such a copy), and three Main-only routes: the folder and ZIP file pickers and opening
        // a listed Skill's folder by its id. None of them loads a Skill for a task. Adds trusting
        // and withdrawing trust of one workspace's Skills as a whole (CommandInvocation, both
        // surfaces), the preload's `trustWorkspaceSkills` and `untrustWorkspaceSkills`, and
        // pinning a Skill into every request (CommandInvocation, both surfaces), the preload's
        // `setSkillPinned`.
        ("agent_skills", 13),
        // Settings → 插件: list and preview (ReadOnly); import, trust, untrust, enable,
        // discard an update and uninstall (CommandInvocation; import copies a folder or unpacks
        // a ZIP file into Aura's own, uninstall deletes only such a copy), and three Main-only
        // routes: the folder and ZIP file pickers and opening an installed plugin's folder by
        // its name. None of them runs anything a plugin brings. Adds installing a folder as a
        // plugin in development (CommandInvocation, both surfaces): recorded where it is, never
        // copied, and not trusted; the preload's `addDevelopmentPlugin`. Adds a ready plugin's
        // theme (ReadOnly) and exporting a plugin as a ZIP file (CommandInvocation; the
        // renderer names the plugin, Main asks where to save it and Core writes the file), the
        // preload's `getPluginTheme` and `exportPlugin`. Adds what only the plugin page
        // changes: the background service's switch, the plugin's own settings, its scope and
        // allowlist (CommandInvocation), the preload's `configurePlugin`, and a secret
        // setting's value on its own SecretInput frame, the preload's `setPluginSecret`.
        ("agent_plugins", 16),
        // A plugin's panel acting in its conversation: Main calls these for the panel's page,
        // so none of them is on the renderer's surface.
        ("agent_plugin_session", 0),
        // Adds the six tool-credential routes: list, outcome, clear and recover as
        // `TrustedRenderer`, create and rotate on the single-use `SecretInput` channel. All six
        // are bound by `preload/tool-credentials.ts`; the secret pair goes through its
        // `withSecret` path, never an ordinary request. The 17 old P07 Draft,
        // package and long-operation routes are retired; packages use the `package` module.
        ("tool", 17),
        // Adds the three configuration-recovery routes (notice, plan, apply) as
        // `TrustedRenderer`, bound by the preload's `invokeRecovery`; apply binds the previewed
        // plan, and none of them is reachable by a model tool. `core.restart` is Main's own
        // restart of a Core that sends no heartbeat.
        ("runtime", 11),
        ("terminal_input", 5),
        // 设置 → 通用: read (ReadOnly) and save (CommandInvocation, at the revision shown)
        // the interface settings — the session's debugging information and the default
        // terminal. `TrustedRenderer` on Main, `AuthenticatedMain` on Core; they start nothing.
        ("ui", 2),
        // 设置 → 系统 → 存储: the overview, checking a folder, asking for a move and taking it back,
        // dismissing why the last one did not happen, listing the old data and removing what the
        // user picked of it (ReadOnly and CommandInvocation, both surfaces), and Main's own
        // folder dialog, opening a part's folder, closing Aura for the launcher's move and
        // closing it for the installed setup program, which moves the installation (Main only).
        // Preload also lists checkpoints and applies a confirmed checkpoint change.
        // Neither route can be invoked by a model.
        ("storage", 13),
    ];

    /// The two surfaces are not symmetric, and the difference is deliberate. Every
    /// method that reaches the renderer is a Main entry; these are the ones that
    /// exist only there, because Electron main or the renderer performs them without
    /// a Core command: the native directory dialog and folder operations, the local
    /// read models, and attaching the file the user picked as a read-only external
    /// grant.
    const MAIN_ONLY: [&str; 33] = [
        "agent.commands.open_directory",
        // Main opens the Chrome extension's folder in the file manager.
        "chrome.extension.open_folder",
        "agent.files.open_outside",
        "agent.links.open",
        "agent.clipboard.write",
        "agent.submission.resolve",
        "agent.hooks.select_directory",
        "agent.plugins.open_directory",
        "agent.plugins.select_archive",
        "agent.plugins.select_directory",
        "agent.skills.open_directory",
        "agent.skills.select_archive",
        "agent.skills.select_directory",
        // Main's own dialog for the folder new worktrees go under.
        "agent.team.worktrees.location.select",
        // Main opens a sub-agent's worktree folder that Core names.
        "agent.team.worktree.open",
        "memory.instructions.open_directory",
        "memory.vault.open_directory",
        "memory.vault.export",
        "memory.import.choose",
        "git.installation.open",
        "core.health.get",
        "core.restart",
        "security.external_grant.attach_read_only",
        "workspace.archive",
        "workspace.delete",
        "workspace.relocate",
        "workspace.select_directory",
        "workspace_files.get",
        "workspace_session.get",
        "storage.select_folder",
        "storage.open_folder",
        "storage.restart",
        "storage.move_install",
    ];

    /// The Core surface holds the authoritative commands. These have no renderer
    /// entry: internal broker channels, the runtime ledger, host preparation,
    /// and lifecycle handshakes. Git reads use the authenticated Main bridge.
    const CORE_ONLY: [&str; 38] = [
        "media.host.read",
        "media.host.result",
        // Where an attached file outside the workspace is now, for Main to stream or open
        // it; the window names the attachment and never learns the place.
        "agent.attachments.locate",
        "agent.submission.receipt",
        "agent.attachments.entry",
        // Where a sub-agent's worktree is, for Main to open it; the window never learns it.
        "agent.team.worktree.folder",
        "agent.files.mentioned",
        "memory.export.prepare",
        "memory.export.entry",
        "memory.export.chunk",
        "memory.export.close",
        "memory.import.prepare",
        "aura.cancel",
        "broker.context",
        "broker.http_read",
        "broker.tools",
        "runtime.command_outcome",
        // Main says it is quitting before it stops Core, so the Store may record a
        // normal exit; the window never asks for it.
        "runtime.prepare_exit",
        "runtime.installer_exit",
        // Main is the browser host; it answers Core's browser command here. The window has
        // no way to it.
        "browser.host.result",
        "security.external_grant.attach_read_only_selected",
        "security.host_preparation.probe",
        "security.host_preparation.resolve",
        "workspace.lifecycle.begin",
        "workspace.lifecycle.prepare",
        "workspace.lifecycle.prepare_delivered",
        "workspace.lifecycle.renderer_unavailable",
        // Main calls these for a plugin's panel, naming the plugin and the conversation from the
        // panel that called; the window and the panel's page never reach Core's surface.
        "agent.plugin_session.state",
        "agent.plugin_session.events",
        "agent.plugin_session.send",
        "agent.plugin_session.run",
        "agent.plugin_session.stop",
        "agent.plugin_session.settings",
        "agent.plugin_session.set_setting",
        "agent.plugin_session.panel",
        "agent.plugin_session.log",
        "agent.plugin_session.notify",
        "agent.plugin_session.status",
    ];

    /// The closed credential and terminal input routes cannot carry values in JSON.
    const SECRET_MAIN: [&str; 8] = [
        "models.endpoint.configure_credential",
        "models.endpoint.create_with_credential",
        "models.endpoint.replace_credential",
        "tools.credential.create",
        "tools.credential.rotate",
        "terminal.user.sensitive.submit",
        "agent.mcp.secret.set",
        "agent.plugins.secret.set",
    ];

    #[test]
    fn memory_settings_use_the_audited_surfaces() {
        for (method, idempotency) in [
            ("memory.instructions.get", RouteIdempotency::ReadOnly),
            ("memory.instructions.save", RouteIdempotency::CommandInvocation),
            ("memory.instructions.restore", RouteIdempotency::CommandInvocation),
            ("memory.vault.forget", RouteIdempotency::CommandInvocation),
            ("memory.vault.restore", RouteIdempotency::CommandInvocation),
            ("memory.vault.forgotten", RouteIdempotency::ReadOnly),
            ("memory.vault.standing.list", RouteIdempotency::ReadOnly),
            ("memory.vault.standing.set", RouteIdempotency::CommandInvocation),
            ("memory.semantic.retry", RouteIdempotency::CommandInvocation),
            ("memory.import.projects", RouteIdempotency::ReadOnly),
            ("memory.import.get", RouteIdempotency::ReadOnly),
            ("memory.import.confirm", RouteIdempotency::CommandInvocation),
            ("memory.import.switch_mode", RouteIdempotency::CommandInvocation),
            ("memory.import.advance", RouteIdempotency::CommandInvocation),
            ("memory.import.cancel", RouteIdempotency::CommandInvocation),
            ("memory.maintenance.retry", RouteIdempotency::CommandInvocation),
        ] {
            for (surface, auth) in [
                (RouteSurface::Main, RouteAuth::TrustedRenderer),
                (RouteSurface::Core, RouteAuth::AuthenticatedMain),
            ] {
                let route = registry()
                    .find(|route| route.method == method && route.surface == surface)
                    .expect("the requested settings bridge exists");
                assert_eq!(route.owner, RouteOwner::Memory);
                assert_eq!(route.auth, auth);
                assert_eq!(route.idempotency, idempotency);
            }
        }
        let open = "memory.instructions.open_directory";
        assert!(core_route(open).is_none());
        let route = registry().find(|route| route.method == open).expect("Main opens the folder");
        assert_eq!(route.surface, RouteSurface::Main);
        assert_eq!(route.auth, RouteAuth::TrustedRenderer);

        let main = |method| {
            registry().find(|route| route.surface == RouteSurface::Main && route.method == method)
        };
        let choose = main("memory.import.choose").expect("Main owns the source picker");
        assert_eq!(choose.auth, RouteAuth::TrustedRenderer);
        assert_eq!(choose.request_type, "MemoryImportPick");
        assert!(core_route(choose.method).is_none());
        let prepare = core_route("memory.import.prepare").expect("only Main sends selected paths");
        assert_eq!(prepare.auth, RouteAuth::AuthenticatedMain);
        assert_eq!(prepare.request_type, "MemoryImportPrepare");
        assert!(main(prepare.method).is_none());
    }

    #[test]
    fn r03_registry_is_closed_and_secret_routes_remain_separate() {
        let mut keys = BTreeSet::new();
        for route in registry() {
            assert!(keys.insert((format!("{:?}", route.surface), route.method)));
            assert!(!route.request_type.is_empty() && !route.response_type.is_empty());
            if route.auth == RouteAuth::SecretInput {
                assert!(
                    matches!(route.owner, RouteOwner::Model | RouteOwner::Tool)
                        || (route.owner == RouteOwner::Agent
                            && matches!(
                                route.method,
                                "terminal.user.sensitive.submit"
                                    | "agent.mcp.secret.set"
                                    | "agent.plugins.secret.set"
                            )),
                    "{} is outside the closed secret input surface",
                    route.method
                );
                assert_ne!(route.idempotency, RouteIdempotency::ReadOnly);
            }
            assert!(!route.test_only && !route.method.contains("e2e"));
        }

        // The renderer-reachable surface is exactly the audited set, module by
        // module: a route added to Main is a new capability for the renderer and has
        // to be accepted here on purpose. A stale count is how this inventory went
        // unnoticed before, so the per-module table is compared rather than the
        // total alone.
        let modules: [(&str, &[RouteDescriptor]); 26] = [
            ("media", media::ROUTES),
            ("browser", browser::ROUTES),
            ("chrome", chrome::ROUTES),
            ("computer", computer::ROUTES),
            ("memory", memory::ROUTES),
            ("memory_embedding", memory_embedding::ROUTES),
            ("memory_canvas", memory_canvas::ROUTES),
            ("workspace", workspace::ROUTES),
            ("git", git::ROUTES),
            ("package", package::ROUTES),
            ("security", security::ROUTES),
            ("model", model::ROUTES),
            ("agent", agent::ROUTES),
            ("agent_hooks", agent_hooks::ROUTES),
            ("agent_mcp", agent_mcp::ROUTES),
            ("agent_plugins", agent_plugins::ROUTES),
            ("agent_plugin_session", agent_plugin_session::ROUTES),
            ("agent_skills", agent_skills::ROUTES),
            ("agent_worktrees", agent_worktrees::ROUTES),
            ("agent_team_settings", agent_team_settings::ROUTES),
            ("tool", tool::ROUTES),
            ("runtime", runtime::ROUTES),
            ("terminal", terminal::ROUTES),
            ("terminal_input", terminal_input::ROUTES),
            ("ui", ui::ROUTES),
            ("storage", storage::ROUTES),
        ];
        for (name, routes) in modules {
            let expected = MAIN_PER_MODULE
                .iter()
                .find_map(|(module, count)| (*module == name).then_some(*count))
                .expect("every module is audited");
            let actual = routes.iter().filter(|r| r.surface == RouteSurface::Main).count();
            assert_eq!(
                actual, expected,
                "{name} changed the Main surface: audit the new route, its \
                 authentication class and its preload binding before updating the table"
            );
        }

        // Authentication classes do not leak across surfaces: a renderer entry is
        // either trusted-renderer or the single-use secret channel, never the
        // authenticated main class that Core commands use, and no test-only route is
        // reachable from the renderer at all.
        let main: Vec<&RouteDescriptor> =
            registry().filter(|r| r.surface == RouteSurface::Main).collect();
        assert_eq!(main.len(), MAIN_PER_MODULE.iter().map(|(_, n)| n).sum::<usize>());
        for route in &main {
            assert_ne!(
                route.auth,
                RouteAuth::AuthenticatedMain,
                "{} is renderer-reachable but authenticated as a Core command",
                route.method
            );
            assert!(
                !route.test_only,
                "{} is a test-only route on the renderer surface",
                route.method
            );
        }
        let secret: BTreeSet<&str> =
            main.iter().filter(|r| r.auth == RouteAuth::SecretInput).map(|r| r.method).collect();
        assert_eq!(secret, SECRET_MAIN.into_iter().collect::<BTreeSet<_>>());

        for (surface, auth) in [
            (RouteSurface::Main, RouteAuth::TrustedRenderer),
            (RouteSurface::Core, RouteAuth::AuthenticatedMain),
        ] {
            for (method, request, response, idempotency) in [
                (
                    "storage.checkpoints.list",
                    "CheckpointQuery",
                    "CheckpointReport",
                    RouteIdempotency::ReadOnly,
                ),
                (
                    "storage.checkpoints.apply",
                    "CheckpointCommand",
                    "CheckpointResult",
                    RouteIdempotency::CommandInvocation,
                ),
            ] {
                let descriptor = registry()
                    .find(|route| route.surface == surface && route.method == method)
                    .expect("checkpoint management requires both audited surfaces");
                assert_eq!(descriptor.owner, RouteOwner::Agent);
                assert_eq!(descriptor.auth, auth);
                assert_eq!(descriptor.idempotency, idempotency);
                assert_eq!(descriptor.cancellation, RouteCancellation::None);
                assert_eq!(
                    (descriptor.request_type, descriptor.response_type),
                    (request, response)
                );
                assert!(!descriptor.test_only);
            }
            let activity_query = registry()
                .find(|route| route.surface == surface && route.method == "agent.activity.query")
                .expect("the activity query is exposed on both audited surfaces");
            assert_eq!(activity_query.owner, RouteOwner::Agent);
            assert_eq!(activity_query.auth, auth);
            assert_eq!(activity_query.idempotency, RouteIdempotency::ReadOnly);
            assert_eq!(activity_query.cancellation, RouteCancellation::None);
            assert_eq!(activity_query.request_type, "ActivityQueryRequestV1");
            assert_eq!(activity_query.response_type, "ActivityQueryResponseV1");
            assert!(!activity_query.test_only);
        }

        let main_methods: BTreeSet<&str> = main.iter().map(|r| r.method).collect();
        let core_methods: BTreeSet<&str> =
            registry().filter(|r| r.surface == RouteSurface::Core).map(|r| r.method).collect();
        let main_only: BTreeSet<&str> = main_methods.difference(&core_methods).copied().collect();
        let core_only: BTreeSet<&str> = core_methods.difference(&main_methods).copied().collect();
        assert_eq!(main_only, MAIN_ONLY.into_iter().collect::<BTreeSet<_>>());
        assert_eq!(core_only, CORE_ONLY.into_iter().collect::<BTreeSet<_>>());

        assert!(core_route("__proto__").is_none());
        assert!(!side_effecting("runtime.readiness"));
        assert!(side_effecting("fs.write_file"));
        assert!(side_effecting("models.endpoint.configure_credential"));
    }
}
