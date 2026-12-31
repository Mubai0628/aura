import { ChosenSkillsLine } from '../composer-skills/SkillChoice';
import { MessageReferencesLine } from '../composer-references/MessageReferences';
import { MessageAttachments } from '../composer-attachments/MessageAttachments';
import { MessageSenderLine } from './MessageSenderLine';
import {
  createContext,
  useContext,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import type { AgentTurnView, AgentUserMessageView } from '@aura/contracts/generated';
import { CollapsibleUserMessage } from './CollapsibleUserMessage';
import {
  isGuaranteedCollapsibleBytes,
  isGuaranteedCollapsibleText,
} from './collapsed-text-preview';
import { MessageText } from './MessageText';
import { UserCopy } from './ReplyActions';
import { MessageEditor } from './MessageEditor';
import { terminalTurn } from './turn-state';
import type { BranchMade } from './branch';

interface EditOptions {
  session: string;
  stopFollowing: () => void;
  onBranched: ((made: BranchMade) => void) | undefined;
}

const Edits = createContext<
  | (EditOptions & {
      editing: string | undefined;
      select: (turn: string | undefined) => void;
    })
  | null
>(null);

export function MessageEdits({
  children,
  session,
  stopFollowing,
  onBranched,
}: EditOptions & { children: ReactNode }) {
  const [editing, select] = useState<string>();
  const value = useMemo(
    () => ({ session, stopFollowing, onBranched, editing, select }),
    [session, stopFollowing, onBranched, editing],
  );
  return <Edits.Provider value={value}>{children}</Edits.Provider>;
}

export function UserMessage({
  item,
  rootMessage,
  flightHidden = false,
  recent = true,
}: {
  item: AgentTurnView;
  rootMessage: AgentUserMessageView;
  flightHidden?: boolean | undefined;
  recent?: boolean | undefined;
}) {
  const context = useContext(Edits)!;
  const turn = item.turn.turn_task_id;
  const editing = context.editing === turn;
  const pencil = useRef<HTMLButtonElement>(null);
  const returnTo = useRef<number | undefined>(undefined);
  const canEdit =
    context.onBranched &&
    terminalTurn(item.turn.state.state) &&
    !item.auto_continued &&
    !item.peer_input &&
    item.source?.kind !== 'recover' &&
    !rootMessage.sender &&
    rootMessage.origin?.origin === 'user_input';
  function begin() {
    context.stopFollowing();
    returnTo.current = pencil.current?.getBoundingClientRect().bottom;
    context.select(turn);
  }
  useLayoutEffect(() => {
    if (editing || returnTo.current === undefined) return;
    const y = returnTo.current;
    returnTo.current = undefined;
    const node = pencil.current;
    if (!node) return;
    const viewport = node.closest('.conversation-scroll');
    if (viewport) viewport.scrollTop += node.getBoundingClientRect().bottom - y;
    node.focus({ preventScroll: true });
  }, [editing]);

  if (editing && context.onBranched) {
    const open = context.onBranched;
    return (
      <MessageEditor
        target={{ message: rootMessage, session: context.session, turn }}
        cancel={() => context.select(undefined)}
        open={(made) => {
          context.select(undefined);
          open(made);
        }}
      />
    );
  }
  const hasAttachments = Boolean(rootMessage.attachments?.length);
  const hasCollapsibleBody =
    rootMessage.total_bytes > 0 ||
    Boolean(rootMessage.references?.length) ||
    Boolean(rootMessage.skills?.length) ||
    Boolean(rootMessage.sender) ||
    !hasAttachments;
  return (
    <article
      className={flightHidden ? 'agent-user-message agent-flight-hidden' : 'agent-user-message'}
    >
      <MessageAttachments sessionId={context.session} attachments={rootMessage.attachments ?? []} />
      {hasCollapsibleBody ? (
        <CollapsibleUserMessage
          choiceKey={rootMessage.event_id}
          initialCollapsible={
            isGuaranteedCollapsibleText(rootMessage.text) ||
            isGuaranteedCollapsibleBytes(rootMessage.total_bytes)
          }
          onInteract={context.stopFollowing}
          persistence={{
            sessionId: item.turn.session_id,
            turnTaskId: turn,
            persistToDisk: recent,
            field: { kind: 'userFold', eventId: rootMessage.event_id },
          }}
        >
          {rootMessage.total_bytes > 0 || (!hasAttachments && !rootMessage.references?.length) ? (
            <MessageText
              sessionId={context.session}
              source={{ kind: 'user', event_id: rootMessage.event_id }}
              preview={rootMessage.text}
              totalBytes={rootMessage.total_bytes}
              sealedRevision={rootMessage.sealed_revision}
              role="user"
            />
          ) : null}
          <MessageReferencesLine references={rootMessage.references} />
          <ChosenSkillsLine skills={rootMessage.skills} />
          <MessageSenderLine sender={rootMessage.sender} />
        </CollapsibleUserMessage>
      ) : null}
      <UserCopy
        onEdit={canEdit ? (context.editing ? null : begin) : undefined}
        editRef={pencil}
        sessionId={context.session}
        eventId={rootMessage.event_id}
        totalBytes={rootMessage.total_bytes}
      />
    </article>
  );
}
