import { AppIcon } from '../../app-icons';
import { Stone } from '../../ui/Stone';

/**
 * Moving between the questions of one card: the one before, a square for each (filled once
 * answered), and the one after.
 */
export function QueryPager({
  count,
  current,
  answered,
  disabled,
  onShow,
}: {
  count: number;
  current: number;
  answered: readonly boolean[];
  disabled: boolean;
  onShow: (index: number) => void;
}) {
  return (
    <div className="agent-query-pager" role="group" aria-label="切换问题">
      <Stone
        disabled={disabled || current === 0}
        label="上一题"
        onClick={() => onShow(current - 1)}
      >
        <AppIcon name="chevron-left" />
      </Stone>
      <span className="agent-query-dots">
        {Array.from({ length: count }, (_, index) => (
          <button
            type="button"
            key={index}
            className="agent-query-dot"
            aria-label={`第 ${index + 1} 题${answered[index] ? '（已答）' : ''}`}
            aria-current={index === current ? 'step' : undefined}
            data-answered={answered[index] || undefined}
            disabled={disabled}
            onClick={() => onShow(index)}
          />
        ))}
      </span>
      <Stone
        disabled={disabled || current === count - 1}
        label="下一题"
        onClick={() => onShow(current + 1)}
      >
        <AppIcon name="chevron-right" />
      </Stone>
    </div>
  );
}
