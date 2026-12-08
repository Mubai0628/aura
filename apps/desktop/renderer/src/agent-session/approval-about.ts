import type { ExecutionApprovalView } from '@aura/contracts/generated';
import {
  externalTargets,
  mcpResource,
  packageResource,
  workspaceTargets,
  type ExternalTarget,
  type McpServerResource,
  type PackageResource,
  type WorkspaceTarget,
} from './approval-facts';
import { chromeFacts, type ChromeFacts } from './chrome-approval-facts';
import { computerFacts, type ComputerFacts } from './computer-approval-facts';

const NATIVE_BACKEND_ID = 'windows-user-native-v1';

/** What an approval is about, read from the operation as Core froze it. */
export interface ApprovalAbout {
  readonly tool: string;
  readonly action: Readonly<Record<string, unknown>>;
  /** Only what this answer is asked for: what an earlier answer covers is not asked again. */
  readonly requested: readonly string[];
  readonly external: readonly ExternalTarget[];
  readonly workspace: readonly WorkspaceTarget[];
  readonly installed: PackageResource | undefined;
  readonly mcp: McpServerResource | undefined;
  readonly chrome: ChromeFacts | undefined;
  readonly computer: ComputerFacts | undefined;
  readonly memory: boolean;
  readonly init: boolean;
  readonly command: boolean;
  readonly git: boolean;
  readonly shell: boolean;
  /** Runs a web tool of Aura's own. */
  readonly network: boolean;
  /** Asks for files, so the session answer covers the files named. */
  readonly files: boolean;
  /** It runs as the user, or in the restricted account. */
  readonly runs: 'native' | 'restricted' | 'other';
  /** The command writes outside the workspace. */
  readonly outside: boolean;
  /** The deletion skips the Recycle Bin. */
  readonly deletes: boolean;
  /** The credentials the command declared. */
  readonly secrets: readonly string[];
  /** A worktree that is merged back or dropped, with the sub-agent that worked in it. */
  readonly worktree: { readonly agent: string | undefined } | undefined;
}

const text = (value: unknown) => (typeof value === 'string' ? value : '');

export function approvalAbout(view: ExecutionApprovalView): ApprovalAbout {
  const { content } = view.operation;
  const tool = content.action_kind;
  const raw: unknown = content.action;
  const action =
    raw && typeof raw === 'object' && !Array.isArray(raw) ? (raw as Record<string, unknown>) : {};
  const requested: readonly string[] = view.requested_capabilities ?? content.capabilities;
  const risks = (content.risks ?? []) as readonly string[];
  const external = externalTargets(view);
  const workspace = workspaceTargets(view);
  const shell = ['shell.powershell', 'shell.cmd', 'terminal.open', 'terminal.write'].includes(tool);
  return {
    tool,
    action,
    requested,
    external,
    workspace,
    installed: packageResource(view),
    mcp: mcpResource(view),
    chrome: chromeFacts(view),
    computer: computerFacts(view),
    memory: content.resources.some((resource) => resource.scope_kind === 'memory_vault'),
    init: tool === 'workspace_init.complete',
    command: ['commands.save', 'commands.delete'].includes(tool),
    git:
      view.backend.class === 'native' &&
      view.backend.id === 'agent-native-git-v1' &&
      ['git.commit', 'git.branch', 'git.sync', 'git.push'].includes(tool),
    shell,
    network: !shell && (content.capabilities as readonly string[]).includes('ordinary_network'),
    files:
      (workspace.length > 0 || external.length > 0) &&
      requested.some((capability) =>
        /^(workspace|external)_file_(read|write|create|delete|move)$/u.test(capability),
      ),
    runs:
      view.backend.class === 'native' || view.backend.id === NATIVE_BACKEND_ID
        ? 'native'
        : ['restricted_user_offline', 'restricted_user_online'].includes(view.backend.class)
          ? 'restricted'
          : 'other',
    outside: shell && risks.includes('outside_workspace_write'),
    deletes: risks.includes('permanent_file_deletion'),
    secrets:
      shell && Array.isArray(action.secret_environment)
        ? action.secret_environment.filter((name): name is string => typeof name === 'string')
        : [],
    worktree: ['agents.merge', 'agents.discard'].includes(tool)
      ? { agent: text(action.agent) || undefined }
      : undefined,
  };
}

/** The words a command runs, or types into a terminal. */
export const commandText = ({ action }: ApprovalAbout) => text(action.script) || text(action.input);

/** What the call acts on, for the card's first line: the first of them, and how many there are. */
export function approvalTarget(
  about: ApprovalAbout,
): { readonly first: string; readonly more?: string } | undefined {
  const several = (all: readonly string[], unit: string) =>
    all[0] === undefined
      ? undefined
      : { first: all[0], ...(all.length > 1 ? { more: `等 ${all.length} ${unit}` } : {}) };
  const { action } = about;
  if (about.shell) {
    const lines = commandText(about)
      .split(/\r?\n/u)
      .map((line) => line.trim())
      .filter(Boolean);
    return several(lines, '行');
  }
  // The program stands on a line of its own, with its icon.
  if (about.computer || about.memory || about.init) return undefined;
  if (about.installed) return { first: about.tool };
  if (about.mcp) return { first: about.tool.replace(/^mcp\./u, '') };
  if (about.command) {
    const name = text((action.input as Record<string, unknown> | undefined)?.name);
    return name ? { first: `/${name}` } : undefined;
  }
  if (about.chrome) return about.chrome.origin ? { first: about.chrome.origin } : undefined;
  if (about.tool === 'git.branch') return { first: text(action.name) };
  if (about.network) {
    if (about.tool === 'web.search')
      return text(action.query) ? { first: text(action.query) } : undefined;
    try {
      return { first: new URL(text(action.url)).host };
    } catch {
      return undefined;
    }
  }
  // Outside targets have a line of their own, with how far each one reaches.
  return several(
    about.workspace.map((target) => target.display),
    '个',
  );
}
