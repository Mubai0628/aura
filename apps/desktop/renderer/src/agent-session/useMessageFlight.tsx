import type { AgentSessionProjection } from '@aura/contracts/generated';
import {
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
  type ReactNode,
  type RefObject,
} from 'react';
import { createPortal, flushSync } from 'react-dom';
import { SendingAttachments } from '../composer-attachments/MessageAttachments';
import type { SendingAttachmentPreview } from '../composer-attachments/attachment-files';
import { cachedPicture } from '../composer-attachments/picture-reads';
import { MessageReferencesLine } from '../composer-references/MessageReferences';
import { ChosenSkillsLine } from '../composer-skills/SkillChoice';
import { MarkdownBlocks } from '../markdown-body';
import { still } from '../motion/still';
import { ToolIcon } from '../tool-icon';
import {
  clearActiveFlight,
  consumeAdditionFlight,
  consumePendingAdditionFlight,
  getActiveFlight,
  isFlightPlayed,
  markFlightPlayed,
  setActiveFlight,
  subscribeActiveFlight,
  WAY_MS,
} from './message-flight';
import { sliceCollapsedMarkdownPrefix } from './collapsed-text-preview';
import type { Sending } from './sending';
import { collapsedUserMessageHeight } from './user-message-collapse';
import './collapsible-user-message.css';

const EASE_X = 'cubic-bezier(0.38, 0.12, 0.2, 1)';
const EASE_Y = 'cubic-bezier(0.44, 0.06, 0.18, 1)';

let nextAdditionFlightId = 1;

function findTurnUserBubble(container: HTMLElement, turnId: string): HTMLElement | null {
  const turns = container.querySelectorAll<HTMLElement>('.agent-turn');
  for (const turn of turns) {
    if (turn.dataset.turnId === turnId) {
      return turn.querySelector<HTMLElement>('.agent-user-message');
    }
  }
  return null;
}

function findPendingAdditionBubble(container: HTMLElement, additionId: string): HTMLElement | null {
  const additions = container.querySelectorAll<HTMLElement>('.agent-pending-addition');
  for (const addition of additions) {
    if (addition.dataset.additionId === additionId) {
      return addition;
    }
  }
  return null;
}

function syncDockClearance(flightHost: HTMLElement, messages: HTMLElement | null): void {
  const dock = flightHost.querySelector<HTMLElement>('.conversation-dock');
  const viewport = messages?.closest<HTMLElement>('.conversation-scroll');
  if (!dock || !viewport) return;
  const height = Math.ceil(dock.getBoundingClientRect().height);
  if (height > 0) {
    viewport.style.setProperty('--conversation-dock-clearance', `${height}px`);
  }
}

function readColumnOffsetY(column: HTMLElement | null): number {
  if (!column || typeof DOMMatrixReadOnly === 'undefined') return 0;
  const transform = getComputedStyle(column).transform;
  if (!transform || transform === 'none') return 0;
  return new DOMMatrixReadOnly(transform).m42;
}

/**
 * Animates messages leaving the composer (or queue card on immediate append) along a two-axis
 * GPU-composited arc into their final bubble inside the conversation. Both the ghost flight and
 * the progressive upward displacement of the conversation column run on WAAPI compositor threads
 * without per-frame main-thread scroll writes or layout reads.
 */
export function useMessageFlight({
  sessionId,
  sending,
  projection,
  messagesRef,
  flightHost,
  onFollow,
  isFollowing,
}: {
  sessionId: string | undefined;
  sending: Sending | undefined;
  projection: AgentSessionProjection | undefined;
  messagesRef: RefObject<HTMLDivElement | null>;
  flightHost: HTMLDivElement | null | undefined;
  onFollow: () => void;
  isFollowing?: (() => boolean) | undefined;
}): {
  sendingHidden: boolean;
  hiddenTurnId: string | undefined;
  hiddenAdditionId: string | undefined;
  flightLayer: ReactNode;
} {
  const activeFlight = useSyncExternalStore(subscribeActiveFlight, () =>
    getActiveFlight(sessionId),
  );
  const ghostYRef = useRef<HTMLDivElement>(null);
  const ghostRef = useRef<HTMLElement>(null);
  const arrivedTurnRef = useRef<string | undefined>(undefined);
  const onFollowRef = useRef(onFollow);
  const isFollowingRef = useRef<() => boolean>(isFollowing ?? (() => true));
  const collapsedFlightRef = useRef<{ id: number; clipHeight: number } | undefined>(undefined);
  const knownAdditionIdsRef = useRef<Set<string>>(new Set());
  const additionSessionRef = useRef<string | undefined>(undefined);

  useLayoutEffect(() => {
    onFollowRef.current = onFollow;
    isFollowingRef.current = isFollowing ?? (() => true);
  }, [onFollow, isFollowing]);

  const lastTurn = projection?.turns.at(-1);
  const arrivedTurnId = (() => {
    if (activeFlight?.kind !== 'turn') return undefined;
    if (projection?.session_id !== activeFlight.sessionId || !lastTurn) return undefined;
    if (lastTurn.turn.turn_task_id !== activeFlight.afterTurnId) {
      return lastTurn.turn.turn_task_id;
    }
    return undefined;
  })();

  useLayoutEffect(() => {
    arrivedTurnRef.current = arrivedTurnId;
  }, [arrivedTurnId]);

  useLayoutEffect(() => {
    if (activeFlight?.kind === 'turn' && !sending && !arrivedTurnId) {
      clearActiveFlight(activeFlight.sessionId, activeFlight.id);
    }
  }, [activeFlight, sending, arrivedTurnId]);

  useLayoutEffect(() => {
    const flight = sending?.flight;
    if (!flight || isFlightPlayed(flight.id) || !sessionId || !flightHost) return;
    markFlightPlayed(flight.id);
    if (still()) {
      syncDockClearance(flightHost, messagesRef.current);
      onFollow();
      return;
    }
    setActiveFlight({
      kind: 'turn',
      id: flight.id,
      sessionId,
      text: sending.text,
      files: sending.files,
      ...(sending.attachments?.length ? { attachments: sending.attachments } : {}),
      ...(sending.references?.length ? { references: sending.references } : {}),
      ...(sending.skills?.length ? { skills: sending.skills } : {}),
      from: flight.from,
      composerBox: flight.composerBox,
      afterTurnId:
        sending.afterTurnId ??
        (projection?.session_id === sessionId
          ? projection.turns.at(-1)?.turn.turn_task_id
          : undefined),
      startedAt: performance.now(),
    });
  }, [sending, sessionId, flightHost, messagesRef, onFollow, projection]);

  useLayoutEffect(() => {
    if (additionSessionRef.current !== sessionId) {
      additionSessionRef.current = sessionId;
      knownAdditionIdsRef.current = new Set();
    }
    if (!sessionId || projection?.session_id !== sessionId) return;
    const activeTurnId = projection.active?.turn?.turn_task_id;
    const pendingAdditions = (projection.inbox?.messages ?? []).filter(
      (message) =>
        message.destination.lane === 'addition' &&
        (!activeTurnId || message.destination.turn_task_id === activeTurnId),
    );
    const known = knownAdditionIdsRef.current;
    for (const message of pendingAdditions) {
      if (known.has(message.message_id)) continue;
      known.add(message.message_id);
      const origin =
        consumeAdditionFlight(sessionId, message.message_id) ??
        consumePendingAdditionFlight(sessionId);
      if (!origin || !flightHost) continue;
      if (still()) {
        syncDockClearance(flightHost, messagesRef.current);
        onFollow();
        continue;
      }
      const id = nextAdditionFlightId;
      nextAdditionFlightId += 1;
      const attachments: SendingAttachmentPreview[] = (message.attachments ?? []).map(
        (attachment) =>
          attachment.kind === 'image'
            ? {
                id: attachment.artifact_id,
                kind: 'image',
                name: attachment.name,
                src: cachedPicture(sessionId, attachment.artifact_id, attachment.name),
              }
            : {
                id:
                  attachment.kind === 'text'
                    ? attachment.artifact_id
                    : attachment.kind === 'external_file'
                      ? `external:${attachment.external_grant_id}`
                      : attachment.path,
                kind: 'file',
                name: attachment.name,
                bytes: attachment.byte_length,
              },
      );
      setActiveFlight({
        kind: 'addition',
        id,
        sessionId,
        additionId: message.message_id,
        text: message.text,
        files: (message.attachments ?? []).map((attachment) => attachment.name),
        ...(attachments.length ? { attachments } : {}),
        ...(message.references?.length ? { references: message.references } : {}),
        from: origin.from,
        ...(origin.composerBox ? { composerBox: origin.composerBox } : {}),
        startedAt: performance.now(),
      });
    }
  }, [sessionId, projection, flightHost, messagesRef, onFollow]);

  useLayoutEffect(() => {
    if (!activeFlight || !flightHost) return;
    const ghostY = ghostYRef.current;
    const ghost = ghostRef.current;
    const findTarget = (): HTMLElement | null => {
      const container = messagesRef.current;
      if (!container) return null;
      if (activeFlight.kind === 'turn') {
        const turnId = arrivedTurnRef.current;
        if (turnId) {
          const turnBubble = findTurnUserBubble(container, turnId);
          if (turnBubble) return turnBubble;
        }
        return container.querySelector<HTMLElement>('.agent-sending');
      }
      return findPendingAdditionBubble(container, activeFlight.additionId);
    };

    const target = findTarget();
    if (!ghostY || !ghost || !target || !target.isConnected) {
      clearActiveFlight(activeFlight.sessionId, activeFlight.id);
      return;
    }

    const scrollViewport =
      messagesRef.current?.closest<HTMLElement>('.conversation-scroll') ?? null;
    const column = messagesRef.current?.closest<HTMLElement>('.conversation-column') ?? null;
    const oldScrollTop = scrollViewport ? scrollViewport.scrollTop : 0;
    const wasFollowing = isFollowingRef.current();

    // Update dock clearance and scroll once before measuring landing geometry so WAAPI starts
    // from untransformed coordinates.
    syncDockClearance(flightHost, messagesRef.current);

    let deltaScroll = 0;
    if (scrollViewport) {
      const initialMaxScroll = Math.max(
        0,
        scrollViewport.scrollHeight - scrollViewport.clientHeight,
      );
      const targetStyle = getComputedStyle(target);
      const targetMarginTop = parseFloat(targetStyle.marginTop) || 0;
      const targetMarginBottom = parseFloat(targetStyle.marginBottom) || 0;
      const targetRectPre = target.getBoundingClientRect();
      let effectiveOldScrollTop = Math.min(oldScrollTop, initialMaxScroll);
      if (!wasFollowing) {
        const targetSpan = targetRectPre.height + targetMarginTop + targetMarginBottom;
        effectiveOldScrollTop = Math.max(
          0,
          Math.min(initialMaxScroll, initialMaxScroll - targetSpan),
        );
      }
      const viewportRectPre = scrollViewport.getBoundingClientRect();
      const paddingBottom = parseFloat(getComputedStyle(scrollViewport).paddingBottom) || 0;
      const contentBottom = viewportRectPre.bottom - paddingBottom;
      // Anchor the landing scroll to the bubble's bottom above the composer dock so
      // short and collapsed messages finish at the bottom without a mid-flight jump.
      const maxScrollForBubble = Math.max(
        0,
        scrollViewport.scrollTop + (targetRectPre.bottom + targetMarginBottom - contentBottom + 48),
      );
      const cappedMaxScroll = Math.min(initialMaxScroll, maxScrollForBubble);
      if (cappedMaxScroll < initialMaxScroll) {
        scrollViewport.scrollTop = cappedMaxScroll;
      } else {
        onFollowRef.current();
      }
      deltaScroll = Math.max(0, scrollViewport.scrollTop - effectiveOldScrollTop);
    }

    const ghostClip = ghost.querySelector<HTMLElement>('.agent-user-message-clip');
    const targetClip = target.querySelector<HTMLElement>('.agent-user-message-clip');
    const targetIsCollapsed =
      target.dataset.collapsed === 'true' || targetClip?.dataset.collapsed === 'true';
    const locked =
      collapsedFlightRef.current?.id === activeFlight.id ? collapsedFlightRef.current : undefined;
    const isCollapsedTarget = targetIsCollapsed || locked !== undefined;
    const viewportHeight =
      scrollViewport && scrollViewport.clientHeight > 0
        ? scrollViewport.clientHeight
        : window.innerHeight;
    const measuredClipHeight =
      isCollapsedTarget && targetIsCollapsed
        ? (targetClip?.getBoundingClientRect().height ?? 0)
        : 0;

    if (isCollapsedTarget) {
      const clipHeight =
        measuredClipHeight > 0
          ? measuredClipHeight
          : (locked?.clipHeight ?? collapsedUserMessageHeight(viewportHeight));
      collapsedFlightRef.current = { id: activeFlight.id, clipHeight };
      ghost.dataset.collapsed = 'true';
      if (ghostClip) {
        ghostClip.dataset.collapsed = 'true';
        ghostClip.style.height = `${clipHeight}px`;
      }
    } else {
      delete ghost.dataset.collapsed;
      if (ghostClip) {
        delete ghostClip.dataset.collapsed;
        ghostClip.style.height = '';
      }
    }

    const hostRect = flightHost.getBoundingClientRect();
    const bubbleRect = target.getBoundingClientRect();
    const fromBlock = Boolean(activeFlight.from.fromBlock || activeFlight.attachments?.length);
    const wordsEl =
      target.querySelector('.message-attachments') ??
      target.querySelector('.agent-message-text') ??
      target.querySelector('.message-references-line') ??
      target.querySelector('.chosen-skills-line') ??
      target.querySelector('.agent-user-message-inner') ??
      target;
    const wordsRect = wordsEl.getBoundingClientRect();

    const padLeft = wordsRect.left - bubbleRect.left;
    const padTop = wordsRect.top - bubbleRect.top;
    const startX =
      isCollapsedTarget && !fromBlock && activeFlight.composerBox
        ? activeFlight.composerBox.left + padLeft
        : activeFlight.from.x;
    const startY = fromBlock
      ? activeFlight.from.y
      : isCollapsedTarget && activeFlight.composerBox
        ? activeFlight.composerBox.top + 8
        : isCollapsedTarget
          ? Math.max(hostRect.top, activeFlight.from.y)
          : activeFlight.composerBox && activeFlight.from.y < activeFlight.composerBox.top
            ? activeFlight.composerBox.top + 3
            : activeFlight.from.y;

    const finalLeft = wordsRect.left - padLeft - hostRect.left;
    const finalTop = wordsRect.top - padTop - hostRect.top;
    const dx = startX - wordsRect.left;
    const dy = startY - wordsRect.top;
    const baseColumnDocTop = column
      ? column.getBoundingClientRect().top - hostRect.top + (scrollViewport?.scrollTop ?? 0)
      : null;
    const flightStartMs = performance.now();
    let lastSettledTop = finalTop;
    let lastLeft = finalLeft;
    let lastWidth = bubbleRect.width;

    ghostY.style.left = `${finalLeft}px`;
    ghostY.style.top = `${finalTop}px`;
    if (bubbleRect.width > 0) {
      ghostY.style.width = `${bubbleRect.width}px`;
    }
    ghostY.style.transform = '';
    ghost.style.transform = '';
    ghostY.style.visibility = 'visible';

    const canAnimate = typeof ghostY.animate === 'function';
    let columnAnim: Animation | undefined;
    let ghostYAnim: Animation | undefined;
    let ghostAnim: Animation | undefined;
    if (canAnimate) {
      if (deltaScroll > 1 && column && typeof column.animate === 'function') {
        columnAnim = column.animate(
          [
            { transform: `translate3d(0, ${deltaScroll}px, 0)` },
            { transform: 'translate3d(0, 0, 0)' },
          ],
          { duration: WAY_MS, easing: EASE_Y, fill: 'both' },
        );
      }
      ghostYAnim = ghostY.animate(
        [{ transform: `translate3d(0, ${dy}px, 0)` }, { transform: 'translate3d(0, 0, 0)' }],
        { duration: WAY_MS, easing: EASE_Y, fill: 'both' },
      );
      ghostAnim = ghost.animate(
        [{ transform: `translate3d(${dx}px, 0, 0)` }, { transform: 'translate3d(0, 0, 0)' }],
        { duration: WAY_MS, easing: EASE_X, fill: 'both' },
      );
      // Leave `startTime` pending so Chromium synchronizes all three tracks to the first composited frame.
    } else {
      ghostY.style.transform = `translate3d(0, ${dy}px, 0)`;
      ghost.style.transform = `translate3d(${dx}px, 0, 0)`;
    }

    let finished = false;
    let timer = 0;
    const finish = () => {
      if (finished) return;
      finished = true;
      window.clearTimeout(timer);
      columnAnim?.cancel();
      ghostYAnim?.cancel();
      ghostAnim?.cancel();
      flushSync(() => {
        clearActiveFlight(activeFlight.sessionId, activeFlight.id);
      });
      if (scrollViewport && isFollowingRef.current()) {
        const remaining =
          scrollViewport.scrollHeight - scrollViewport.clientHeight - scrollViewport.scrollTop;
        onFollowRef.current();
        if (
          remaining > 4 &&
          remaining < 320 &&
          !still() &&
          column &&
          typeof column.animate === 'function'
        ) {
          column.animate(
            [
              { transform: `translate3d(0, ${remaining}px, 0)` },
              { transform: 'translate3d(0, 0, 0)' },
            ],
            { duration: 240, easing: 'cubic-bezier(0.22, 1, 0.36, 1)', fill: 'backwards' },
          );
        }
      }
    };
    timer = window.setTimeout(finish, WAY_MS + 80);
    if (ghostYAnim) {
      ghostYAnim.onfinish = finish;
    }

    const onWheel = (event: WheelEvent) => {
      if (event.deltaY < 0) columnAnim?.cancel();
    };
    if (scrollViewport) {
      scrollViewport.addEventListener('wheel', onWheel, { passive: true });
    }

    const dock = flightHost.querySelector<HTMLElement>('.conversation-dock');
    const observer =
      typeof ResizeObserver === 'undefined' || (!messagesRef.current && !dock)
        ? undefined
        : new ResizeObserver(() => {
            if (finished) return;
            syncDockClearance(flightHost, messagesRef.current);
            const currentTarget = findTarget();
            if (!currentTarget || !currentTarget.isConnected) return;
            const currentClip = currentTarget.querySelector<HTMLElement>(
              '.agent-user-message-clip',
            );
            const nowCollapsed =
              currentTarget.dataset.collapsed === 'true' ||
              currentClip?.dataset.collapsed === 'true';
            if (isCollapsedTarget && !nowCollapsed) return;

            const nextHostRect = flightHost.getBoundingClientRect();
            const nextBubbleRect = currentTarget.getBoundingClientRect();
            const nextWordsEl =
              currentTarget.querySelector('.message-attachments') ??
              currentTarget.querySelector('.agent-message-text') ??
              currentTarget.querySelector('.message-references-line') ??
              currentTarget.querySelector('.chosen-skills-line') ??
              currentTarget.querySelector('.agent-user-message-inner') ??
              currentTarget;
            const nextWordsRect = nextWordsEl.getBoundingClientRect();
            // Subtracting two transformed rects inside the same column cancels the lagging WAAPI offset.
            const settledTop =
              column && baseColumnDocTop !== null
                ? baseColumnDocTop -
                  (scrollViewport?.scrollTop ?? 0) +
                  (nextBubbleRect.top - column.getBoundingClientRect().top)
                : nextWordsRect.top -
                  readColumnOffsetY(column) -
                  (nextWordsRect.top - nextBubbleRect.top) -
                  nextHostRect.top;
            if (
              performance.now() - flightStartMs <= WAY_MS * 0.65 &&
              Number.isFinite(settledTop) &&
              settledTop + nextBubbleRect.height > 0 &&
              settledTop <= nextHostRect.height &&
              Math.abs(settledTop - lastSettledTop) > 2
            ) {
              lastSettledTop = settledTop;
              ghostY.style.top = `${settledTop}px`;
            }
            const nextLeft = nextBubbleRect.left - nextHostRect.left;
            if (nextBubbleRect.width > 0 && Math.abs(nextBubbleRect.width - lastWidth) > 0.5) {
              lastWidth = nextBubbleRect.width;
              ghostY.style.width = `${nextBubbleRect.width}px`;
              if (Number.isFinite(nextLeft)) {
                lastLeft = nextLeft;
                ghostY.style.left = `${nextLeft}px`;
              }
            } else if (Number.isFinite(nextLeft) && Math.abs(nextLeft - lastLeft) > 0.5) {
              lastLeft = nextLeft;
              ghostY.style.left = `${nextLeft}px`;
            }
          });
    if (messagesRef.current) observer?.observe(messagesRef.current);
    if (dock) observer?.observe(dock);

    return () => {
      finished = true;
      window.clearTimeout(timer);
      if (scrollViewport) scrollViewport.removeEventListener('wheel', onWheel);
      observer?.disconnect();
      columnAnim?.cancel();
      ghostYAnim?.cancel();
      ghostAnim?.cancel();
    };
  }, [activeFlight, flightHost, messagesRef]);

  const hasFlightText = Boolean(activeFlight?.text.trim());
  const hasFlightRefs = Boolean(activeFlight?.references?.length);
  const hasFlightSkills = Boolean(activeFlight?.kind === 'turn' && activeFlight.skills?.length);
  const flightLayer =
    activeFlight && flightHost
      ? createPortal(
          <div className="agent-message-flight-layer" aria-hidden="true">
            <div
              key={activeFlight.id}
              ref={ghostYRef}
              className="agent-sending-flight-y"
              style={{ visibility: 'hidden' }}
            >
              {activeFlight.kind === 'addition' ? (
                <article
                  ref={ghostRef}
                  className="agent-user-message agent-steer-message agent-pending-addition agent-sending-flight"
                >
                  <span className="agent-pending-dots" aria-hidden="true">
                    <i />
                    <i />
                    <i />
                  </span>
                  {activeFlight.attachments?.length ? (
                    <SendingAttachments attachments={activeFlight.attachments} />
                  ) : activeFlight.files.length ? (
                    <p className="agent-sending-files">{activeFlight.files.join('、')}</p>
                  ) : null}
                  {hasFlightText ? (
                    <MarkdownBlocks
                      className="agent-message-text"
                      programs
                      text={activeFlight.text}
                    />
                  ) : null}
                  <MessageReferencesLine references={activeFlight.references} />
                </article>
              ) : (
                <article
                  ref={ghostRef}
                  className="agent-user-message agent-sending agent-sending-flight"
                >
                  {activeFlight.attachments?.length ? (
                    <SendingAttachments attachments={activeFlight.attachments} />
                  ) : activeFlight.files.length ? (
                    <p className="agent-sending-files">{activeFlight.files.join('、')}</p>
                  ) : null}
                  {hasFlightText || hasFlightRefs || hasFlightSkills ? (
                    <>
                      <div className="agent-user-message-clip">
                        <div className="agent-user-message-inner">
                          {hasFlightText ? (
                            <MarkdownBlocks
                              className="agent-message-text"
                              programs
                              text={sliceCollapsedMarkdownPrefix(activeFlight.text)}
                            />
                          ) : null}
                          <MessageReferencesLine references={activeFlight.references} />
                          <ChosenSkillsLine skills={activeFlight.skills} />
                        </div>
                        <div className="agent-user-message-fade" aria-hidden="true" />
                      </div>
                      <div className="agent-user-fold-bar" aria-hidden="true">
                        <span className="agent-user-fold-toggle">
                          <ToolIcon
                            className="agent-user-fold-icon"
                            name="chevron-down"
                            size={13}
                          />
                          <span>展开全部</span>
                        </span>
                      </div>
                    </>
                  ) : null}
                </article>
              )}
            </div>
          </div>,
          flightHost,
        )
      : null;

  return {
    sendingHidden: activeFlight?.kind === 'turn' && !arrivedTurnId,
    hiddenTurnId: activeFlight?.kind === 'turn' ? arrivedTurnId : undefined,
    hiddenAdditionId: activeFlight?.kind === 'addition' ? activeFlight.additionId : undefined,
    flightLayer,
  };
}
