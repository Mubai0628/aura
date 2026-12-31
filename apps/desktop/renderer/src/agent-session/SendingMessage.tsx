import { useLayoutEffect, useRef, useState } from 'react';
import { SendingAttachments } from '../composer-attachments/MessageAttachments';
import { MessageReferencesLine } from '../composer-references/MessageReferences';
import { ChosenSkillsLine } from '../composer-skills/SkillChoice';
import { MarkdownBlocks } from '../markdown-body';
import { ToolIcon } from '../tool-icon';
import {
  isGuaranteedCollapsibleText,
  sliceCollapsedMarkdownPrefix,
} from './collapsed-text-preview';
import type { Sending } from './sending';
import { collapsedUserMessageHeight, shouldAutoCollapseUserMessage } from './user-message-collapse';
import './collapsible-user-message.css';

function measureViewportHeight(el: HTMLElement | null): number {
  const viewport = el?.closest<HTMLElement>('.conversation-scroll');
  if (viewport && viewport.clientHeight > 0) return viewport.clientHeight;
  return typeof window !== 'undefined' ? window.innerHeight : 0;
}

/**
 * The message being sent, in the place the conversation will show it.
 * Attachments always stay visible above the text; long outgoing messages (>2 viewport heights)
 * clamp synchronously before paint so they match the landed `CollapsibleUserMessage` height.
 */
export function SendingMessage({
  sending,
  hidden = false,
}: {
  sending: Sending;
  hidden?: boolean | undefined;
}) {
  const articleRef = useRef<HTMLElement>(null);
  const clipRef = useRef<HTMLDivElement>(null);
  const innerRef = useRef<HTMLDivElement>(null);
  const hasText = Boolean(sending.text.trim());
  const hasReferences = Boolean(sending.references?.length);
  const hasSkills = Boolean(sending.skills?.length);
  const hasBody = hasText || hasReferences || hasSkills;
  const hasRichAttachments = Boolean(sending.attachments?.length);
  const hasLegacyFiles = !hasRichAttachments && Boolean(sending.files.length);
  const guaranteedCollapsed = hasText && isGuaranteedCollapsibleText(sending.text);
  const initialViewportHeight =
    typeof window !== 'undefined' && window.innerHeight > 0 ? window.innerHeight : 720;
  const [fold, setFold] = useState<{ collapsed: boolean; height: number }>(() => ({
    collapsed: guaranteedCollapsed,
    height: collapsedUserMessageHeight(initialViewportHeight),
  }));
  const collapsed = hasBody && fold.collapsed;
  const renderText = guaranteedCollapsed
    ? sliceCollapsedMarkdownPrefix(sending.text)
    : sending.text;

  useLayoutEffect(() => {
    const article = articleRef.current;
    const clip = clipRef.current;
    const inner = innerRef.current;
    if (!article) return;
    if (!hasBody || !clip || !inner) {
      delete article.dataset.collapsed;
      setFold((prev) => (prev.collapsed ? { ...prev, collapsed: false } : prev));
      return;
    }
    const viewportHeight = measureViewportHeight(inner);
    const shouldCollapse =
      guaranteedCollapsed || shouldAutoCollapseUserMessage(inner.scrollHeight, viewportHeight);
    const targetHeight = collapsedUserMessageHeight(viewportHeight);
    if (shouldCollapse) {
      clip.style.height = `${targetHeight}px`;
      clip.dataset.collapsed = 'true';
      article.dataset.collapsed = 'true';
    } else {
      clip.style.height = '';
      delete clip.dataset.collapsed;
      delete article.dataset.collapsed;
    }
    setFold((prev) =>
      prev.collapsed === shouldCollapse && (!shouldCollapse || prev.height === targetHeight)
        ? prev
        : { collapsed: shouldCollapse, height: shouldCollapse ? targetHeight : prev.height },
    );
  }, [
    hasBody,
    guaranteedCollapsed,
    sending.text,
    sending.files,
    sending.attachments,
    sending.references,
    sending.skills,
  ]);

  return (
    <article
      ref={articleRef}
      className={
        hidden
          ? 'agent-user-message agent-sending agent-flight-hidden'
          : 'agent-user-message agent-sending'
      }
      data-collapsed={collapsed ? 'true' : undefined}
      aria-busy="true"
    >
      {hasRichAttachments ? (
        <SendingAttachments attachments={sending.attachments!} />
      ) : hasLegacyFiles ? (
        <p className="agent-sending-files">{sending.files.join('、')}</p>
      ) : null}
      {hasBody ? (
        <>
          <div
            className="agent-user-message-clip"
            data-collapsed={collapsed ? 'true' : undefined}
            style={collapsed ? { height: `${fold.height}px` } : undefined}
            ref={clipRef}
          >
            <div className="agent-user-message-inner" ref={innerRef}>
              {hasText ? (
                <MarkdownBlocks className="agent-message-text" programs text={renderText} />
              ) : null}
              <MessageReferencesLine references={sending.references} />
              <ChosenSkillsLine skills={sending.skills} />
            </div>
            {collapsed ? <div className="agent-user-message-fade" aria-hidden="true" /> : null}
          </div>
          {collapsed ? (
            <div className="agent-user-fold-bar" aria-hidden="true">
              <span className="agent-user-fold-toggle">
                <ToolIcon className="agent-user-fold-icon" name="chevron-down" size={13} />
                <span>展开全部</span>
              </span>
            </div>
          ) : null}
        </>
      ) : null}
      <small className="agent-sending-state">发送中</small>
    </article>
  );
}
