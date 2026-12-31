import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { flushSync } from 'react-dom';
import { still } from '../motion/still';
import { ToolIcon } from '../tool-icon';
import { UserCollapsedRenderContext } from './collapsed-text-preview';
import { cubicBezier } from './message-flight';
import { useTurnChoice, type TurnChoicePersistence } from './turn-choices';
import {
  collapsedUserMessageHeight,
  computeCollapseTargetScrollTop,
  shouldAutoCollapseUserMessage,
} from './user-message-collapse';
import './collapsible-user-message.css';

const FOLD_EASE = cubicBezier(0.22, 1, 0.36, 1);

function measureViewportHeight(el: HTMLElement | null): number {
  const viewport = el?.closest<HTMLElement>('.conversation-scroll');
  if (viewport && viewport.clientHeight > 0) return viewport.clientHeight;
  return typeof window !== 'undefined' ? window.innerHeight : 0;
}

/**
 * Automatically collapses user messages taller than two viewport heights and
 * animates expand / re-collapse transitions via rAF height interpolation.
 * When collapsing from below the message's top edge, `scrollTop` glides upward
 * in lockstep so the reader stays anchored to the collapsed bubble.
 */
export function CollapsibleUserMessage({
  choiceKey,
  children,
  initialCollapsible,
  onInteract,
  persistence,
}: {
  choiceKey: string;
  children: ReactNode;
  initialCollapsible?: boolean | undefined;
  onInteract?: (() => void) | undefined;
  persistence?: TurnChoicePersistence | undefined;
}) {
  const clipRef = useRef<HTMLDivElement>(null);
  const innerRef = useRef<HTMLDivElement>(null);
  const rafRef = useRef<number>(0);
  const animatingRef = useRef(false);
  const [choice, setChoice] = useTurnChoice<'expanded' | 'collapsed' | undefined>(
    `${choiceKey}:user-fold`,
    undefined,
    persistence,
  );
  const choiceRef = useRef(choice);
  const [metrics, setMetrics] = useState<{ collapsible: boolean; collapsedHeight: number }>(() => ({
    collapsible: Boolean(initialCollapsible),
    collapsedHeight: collapsedUserMessageHeight(
      typeof window !== 'undefined' && window.innerHeight > 0 ? window.innerHeight : 720,
    ),
  }));
  const [keepFullDuringAnim, setKeepFullDuringAnim] = useState(false);

  const collapsed = metrics.collapsible && choice !== 'expanded';
  const renderCollapsedPreview = collapsed && !keepFullDuringAnim;

  useLayoutEffect(() => {
    choiceRef.current = choice;
    const clip = clipRef.current;
    const inner = innerRef.current;
    if (!clip || !inner) return;
    const viewportHeight = measureViewportHeight(inner);
    const contentHeight = inner.scrollHeight;
    const nextCollapsible =
      Boolean(initialCollapsible) || shouldAutoCollapseUserMessage(contentHeight, viewportHeight);
    const nextCollapsedHeight = collapsedUserMessageHeight(viewportHeight);
    if (!animatingRef.current) {
      const shouldCollapse = nextCollapsible && choice !== 'expanded';
      clip.style.height = shouldCollapse ? `${nextCollapsedHeight}px` : '';
      if (shouldCollapse) clip.dataset.collapsed = 'true';
      else delete clip.dataset.collapsed;
    }
    setMetrics((prev) =>
      prev.collapsible === nextCollapsible && prev.collapsedHeight === nextCollapsedHeight
        ? prev
        : { collapsible: nextCollapsible, collapsedHeight: nextCollapsedHeight },
    );
  }, [choice, initialCollapsible]);

  useEffect(() => {
    const inner = innerRef.current;
    if (!inner) return;
    const viewport = inner.closest<HTMLElement>('.conversation-scroll');
    const measure = () => {
      const clip = clipRef.current;
      const viewportHeight = measureViewportHeight(inner);
      const contentHeight = inner.scrollHeight;
      const nextCollapsible =
        Boolean(initialCollapsible) || shouldAutoCollapseUserMessage(contentHeight, viewportHeight);
      const nextCollapsedHeight = collapsedUserMessageHeight(viewportHeight);
      if (clip && !animatingRef.current && nextCollapsible && choiceRef.current !== 'expanded') {
        clip.style.height = `${nextCollapsedHeight}px`;
        clip.dataset.collapsed = 'true';
      }
      setMetrics((prev) =>
        prev.collapsible === nextCollapsible && prev.collapsedHeight === nextCollapsedHeight
          ? prev
          : { collapsible: nextCollapsible, collapsedHeight: nextCollapsedHeight },
      );
    };
    if (typeof ResizeObserver === 'undefined') {
      window.addEventListener('resize', measure);
      return () => window.removeEventListener('resize', measure);
    }
    const observer = new ResizeObserver(measure);
    observer.observe(inner);
    if (viewport) observer.observe(viewport);
    window.addEventListener('resize', measure);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', measure);
    };
  }, [initialCollapsible]);

  useLayoutEffect(() => {
    const clip = clipRef.current;
    const inner = innerRef.current;
    if (!clip || !inner || animatingRef.current) return;
    const viewportHeight = measureViewportHeight(inner);
    const shouldCollapse =
      (collapsed || shouldAutoCollapseUserMessage(inner.scrollHeight, viewportHeight)) &&
      choice !== 'expanded';
    const targetHeight = shouldCollapse
      ? collapsedUserMessageHeight(viewportHeight)
      : metrics.collapsedHeight;
    clip.style.height = shouldCollapse ? `${targetHeight}px` : '';
    if (shouldCollapse) clip.dataset.collapsed = 'true';
    else delete clip.dataset.collapsed;
  }, [collapsed, choice, metrics.collapsedHeight]);

  useEffect(() => {
    return () => {
      if (rafRef.current) cancelAnimationFrame(rafRef.current);
      animatingRef.current = false;
    };
  }, []);

  const toggle = () => {
    const clip = clipRef.current;
    const inner = innerRef.current;
    if (!clip || !inner) return;
    onInteract?.();

    if (rafRef.current) {
      cancelAnimationFrame(rafRef.current);
      rafRef.current = 0;
    }
    animatingRef.current = false;
    delete clip.dataset.animating;

    const currentRectHeight = clip.getBoundingClientRect().height;
    const from =
      currentRectHeight > 0
        ? currentRectHeight
        : collapsed
          ? metrics.collapsedHeight
          : inner.scrollHeight;
    const nextCollapsed = !collapsed;
    let to: number;
    if (!nextCollapsed) {
      // Mount the full body synchronously so `scrollHeight` measures the true expanded height.
      flushSync(() => {
        setKeepFullDuringAnim(false);
        setChoice('expanded');
      });
      to = inner.scrollHeight;
    } else {
      setKeepFullDuringAnim(true);
      setChoice('collapsed');
      to = metrics.collapsedHeight;
    }

    const viewport = clip.closest<HTMLElement>('.conversation-scroll');
    const article = clip.closest<HTMLElement>('.agent-user-message');
    const viewportRect = viewport?.getBoundingClientRect();
    const articleRect = article?.getBoundingClientRect();
    const hasScrollAnchor =
      nextCollapsed &&
      viewport !== null &&
      viewportRect !== undefined &&
      articleRect !== undefined &&
      viewportRect.height > 0 &&
      articleRect.height > 0;
    const startScrollTop = viewport?.scrollTop ?? 0;
    const targetScrollTop = hasScrollAnchor
      ? computeCollapseTargetScrollTop({
          startScrollTop,
          startScrollHeight: viewport.scrollHeight,
          clientHeight: viewport.clientHeight,
          articleTopInViewport: articleRect.top - viewportRect.top,
          shrinkBy: Math.max(0, from - to),
        })
      : startScrollTop;

    if (still() || Math.abs(to - from) < 1) {
      if (nextCollapsed) setKeepFullDuringAnim(false);
      clip.style.height = nextCollapsed ? `${to}px` : '';
      if (viewport && hasScrollAnchor) {
        viewport.scrollTop = targetScrollTop;
      }
      clip.dispatchEvent(new CustomEvent('aura-user-fold-settled', { bubbles: true }));
      return;
    }

    const duration = Math.round(
      Math.min(420, Math.max(240, 200 + Math.sqrt(Math.abs(to - from)) * 4)),
    );
    const startedAt = performance.now();
    animatingRef.current = true;
    clip.dataset.animating = 'true';
    clip.style.height = `${from}px`;

    const tick = (now: number) => {
      const progress = Math.min(1, Math.max(0, (now - startedAt) / duration));
      const eased = FOLD_EASE(progress);
      clip.style.height = `${from + (to - from) * eased}px`;
      if (viewport && hasScrollAnchor) {
        const maxScroll = Math.max(0, viewport.scrollHeight - viewport.clientHeight);
        const interpolated = startScrollTop + (targetScrollTop - startScrollTop) * eased;
        viewport.scrollTop = Math.min(interpolated, maxScroll);
      }
      if (progress < 1) {
        rafRef.current = requestAnimationFrame(tick);
        return;
      }
      rafRef.current = 0;
      animatingRef.current = false;
      delete clip.dataset.animating;
      clip.style.height = nextCollapsed ? `${to}px` : '';
      if (nextCollapsed) setKeepFullDuringAnim(false);
      if (viewport && hasScrollAnchor) {
        const maxScroll = Math.max(0, viewport.scrollHeight - viewport.clientHeight);
        viewport.scrollTop = Math.min(targetScrollTop, maxScroll);
      }
      clip.dispatchEvent(new CustomEvent('aura-user-fold-settled', { bubbles: true }));
    };

    rafRef.current = requestAnimationFrame(tick);
  };

  return (
    <>
      <div
        className="agent-user-message-clip"
        data-collapsed={collapsed ? 'true' : undefined}
        ref={clipRef}
      >
        <div className="agent-user-message-inner" ref={innerRef}>
          <UserCollapsedRenderContext.Provider value={renderCollapsedPreview}>
            {children}
          </UserCollapsedRenderContext.Provider>
        </div>
        {metrics.collapsible ? (
          <div className="agent-user-message-fade" aria-hidden="true" />
        ) : null}
      </div>
      {metrics.collapsible ? (
        <div className="agent-user-fold-bar" data-expanded={!collapsed ? 'true' : undefined}>
          <button
            aria-expanded={!collapsed}
            className="agent-user-fold-toggle"
            onClick={toggle}
            type="button"
          >
            <ToolIcon className="agent-user-fold-icon" name="chevron-down" size={13} />
            <span>{collapsed ? '展开全部' : '收起内容'}</span>
          </button>
        </div>
      ) : null}
    </>
  );
}
