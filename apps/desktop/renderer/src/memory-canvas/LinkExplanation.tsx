import type { GraphExplanation } from '@aura/contracts/generated';
import { weightReasons } from './canvas-words';

const percent = (value: number | null | undefined) =>
  value == null ? '—' : `${Math.round(value * 100)}%`;

const SEMANTIC: Record<string, string> = {
  ready: '向量已就绪',
  sampled: '段落多，只比较了代表段',
  uncalibrated: '向量模型没有标定，只按共有的词连线',
  missing: '没有向量，只按共有的词连线',
  pending: '向量还在计算',
  failed: '向量计算失败，只按共有的词连线',
  stale: '向量已过时，等待重算',
  incompatible: '两条笔记的向量来自不同模型',
  disabled: '没有开启语义关联，只按共有的词连线',
};

/** Why a line exists (P10): shared words, closest segments, scores and both ends' weights. */
export function LinkExplanation({
  explanation: { pending, association },
  titles,
}: {
  explanation: GraphExplanation;
  titles: readonly [string, string];
}) {
  if (!association) return pending ? <p className="memory-hint">这条线待更新</p> : null;
  const words = association.shared_words.slice(0, 8);
  const facts: (readonly [string, string])[] = [
    ['向量', SEMANTIC[association.semantic_status] ?? association.semantic_status],
  ];
  if (association.best_segments)
    facts.push([
      '最相近两段',
      `余弦 ${association.best_segments.cosine.toFixed(2)}${association.sampled ? '（代表段）' : ''}`,
    ]);
  if (association.coverage)
    facts.push([
      '双向覆盖',
      `${percent(association.coverage[0])} / ${percent(association.coverage[1])}`,
    ]);
  [association.left_weight, association.right_weight].forEach((weight, i) => {
    if (weight) facts.push([titles[i] ?? '', weightReasons(weight).join('，')]);
  });
  return (
    <>
      {pending ? <p className="memory-hint">这条线待更新，结果可能已经过时</p> : null}
      <dl className="memory-figures">
        {(
          [
            ['关联分', association.q],
            ['共有词', association.r],
            ['向量', association.s],
            ['加权后', association.weighted_q],
          ] as const
        ).map(([name, value]) => (
          <div key={name}>
            <dt>{name}</dt>
            <dd>{percent(value)}</dd>
          </div>
        ))}
      </dl>
      {words.length ? (
        <p className="memory-tags" aria-label="共有的词">
          {words.map((word) => (
            <span key={word.term} className="memory-chip">
              {word.term}
            </span>
          ))}
        </p>
      ) : null}
      <dl className="memory-note-fields">
        {facts.map(([name, value], i) => (
          <div key={i}>
            <dt title={name}>{name}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
    </>
  );
}
