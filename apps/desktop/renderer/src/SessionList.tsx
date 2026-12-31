import { AppIcon } from './app-icons';
import { prefetchAgentSession } from './agent-session/useAgentSession';
import { SidebarItemMenu } from './SidebarItemMenu';
import type { AppScreen, WorkspaceNavigationItem } from './app-shell-types';
import type { SessionActivity, SessionActivityDetails } from './session-activity';
import type { UnseenSessionDetails, UnseenSessions } from './unseen-sessions';
import type { UnseenNoticeKind } from '../../shared/notifications';
import type { AgentSessionWaitingFor } from '@aura/contracts/generated';
import { ListSentinel } from './ui/SkeletonRows';
import { useIncrementalList } from './ui/useIncrementalList';
import { SESSION_DRAG } from './agent-team/graph/drag-data';

/** A conversation the pointer rests on this long is read ahead (`prefetchAgentSession`). */
const RESTING_MS = 80;
let resting: number | undefined;
const rest = (sessionId: string) => {
  window.clearTimeout(resting);
  resting = window.setTimeout(() => prefetchAgentSession(sessionId), RESTING_MS);
};
const leave = () => window.clearTimeout(resting);

const WAITING_WORDS: Record<AgentSessionWaitingFor, string> = {
  approval: '等待审批',
  question: '模型提问中',
  sensitive_input: '等待终端输入',
  context: '等待上下文处理',
};

const NOTICE_WORDS: Record<UnseenNoticeKind, string> = {
  approval: '等待审批',
  question: '模型提问中',
  input: '等待终端输入',
  completed: '有新通知',
  failed: '任务出错或暂停',
  updates: '有新通知',
};

const NOTICE_TOOLTIP: Record<UnseenNoticeKind, string> = {
  approval: '等待审批',
  question: '模型提问中',
  input: '等待终端输入',
  completed: '任务已完成（未查看）',
  failed: '任务出错或已暂停（未查看）',
  updates: '有新更新',
};

function noticeTone(kind: UnseenNoticeKind): 'waiting' | 'failed' | 'completed' {
  if (kind === 'approval' || kind === 'question' || kind === 'input') return 'waiting';
  if (kind === 'failed') return 'failed';
  return 'completed';
}

const NO_UNSEEN: UnseenSessions = new Set();

/**
 * A workspace's conversations in the navigation. The first page is drawn at once and the next as the end of the list comes into view; the
 * open conversation is always drawn, after the pages shown when it is beyond them.
 */
export function SessionList({
  activeScreen,
  activity,
  activityDetails,
  onSelectSession,
  selectedSessionId,
  unseen = NO_UNSEEN,
  unseenDetails,
  workspace,
}: {
  activeScreen: AppScreen;
  activity?: SessionActivity;
  activityDetails?: SessionActivityDetails;
  onSelectSession: (workspaceId: string, sessionId: string) => void;
  selectedSessionId: string;
  /** Legacy unseen set kept for callers that pass only session ids. */
  unseen?: UnseenSessions;
  /** Conversations with unseen notifications and each conversation's notice kind. */
  unseenDetails?: UnseenSessionDetails;
  workspace: WorkspaceNavigationItem;
}) {
  const open = workspace.sessions.findIndex((session) => session.id === selectedSessionId);
  const pages = useIncrementalList(workspace.sessions, undefined, open);
  const row = (session: (typeof workspace.sessions)[number]) => {
    const detail = activityDetails?.get(session.id);
    const liveState = detail?.state ?? activity?.get(session.id);
    const waitingFor = detail?.waitingFor;
    const noticeKind: UnseenNoticeKind | undefined =
      unseenDetails?.get(session.id) ?? (unseen.has(session.id) ? 'completed' : undefined);
    const tone = noticeKind ? noticeTone(noticeKind) : undefined;
    const isWaiting = liveState === 'waiting' || tone === 'waiting';
    const isRunning = !isWaiting && liveState === 'running';
    const visualStatus = isWaiting
      ? 'waiting'
      : isRunning
        ? 'running'
        : tone === 'failed'
          ? 'notice-failed'
          : tone === 'completed'
            ? 'notice-completed'
            : undefined;
    const tooltip = isWaiting
      ? waitingFor
        ? WAITING_WORDS[waitingFor]
        : noticeKind
          ? NOTICE_TOOLTIP[noticeKind]
          : '等待你处理'
      : isRunning
        ? '正在运行'
        : noticeKind
          ? NOTICE_TOOLTIP[noticeKind]
          : undefined;
    const srActivityWord = isWaiting
      ? waitingFor
        ? WAITING_WORDS[waitingFor]
        : noticeKind && tone === 'waiting'
          ? NOTICE_WORDS[noticeKind]
          : '等待你处理'
      : isRunning
        ? '正在运行'
        : undefined;
    const dotClasses = [
      'session-state',
      `state-${session.state}`,
      noticeKind && 'has-notice',
      tone && `notice-${tone}`,
      isRunning && 'is-running',
      isWaiting && 'is-waiting',
      waitingFor && `wait-${waitingFor}`,
    ]
      .filter(Boolean)
      .join(' ');
    return (
      <li key={session.id} className="session-nav-item" data-status={visualStatus}>
        <button
          aria-current={
            activeScreen === 'workspace' && selectedSessionId === session.id ? 'page' : undefined
          }
          className={
            activeScreen === 'workspace' && selectedSessionId === session.id
              ? 'session-row is-active'
              : 'session-row'
          }
          draggable
          onDragStart={(event) => {
            event.dataTransfer.setData(SESSION_DRAG, JSON.stringify({ session_id: session.id }));
            event.dataTransfer.effectAllowed = 'copy';
          }}
          onClick={() => onSelectSession(workspace.id, session.id)}
          onFocus={() => prefetchAgentSession(session.id)}
          onPointerEnter={() => rest(session.id)}
          onPointerLeave={leave}
          title={tooltip}
          type="button"
        >
          <span className={dotClasses} aria-hidden="true" />
          <AppIcon name="chat" size={15} />
          <span>{session.title || '新会话'}</span>
          {srActivityWord ? <span className="sr-only">{srActivityWord}</span> : null}
          {noticeKind && !isWaiting ? (
            <span className="sr-only">{NOTICE_WORDS[noticeKind]}</span>
          ) : null}
        </button>
        <SidebarItemMenu workspace={workspace} session={session} />
      </li>
    );
  };
  return (
    <ul className="session-list">
      {pages.shown.map(row)}
      {pages.more ? <ListSentinel sentinel={pages.sentinel} /> : null}
      {pages.kept ? row(pages.kept) : null}
      {workspace.sessions.length === 0 ? <li className="session-empty">尚未创建会话</li> : null}
    </ul>
  );
}
