import { useMemo, type ReactNode } from 'react';
import { FACET_SHORT } from './canvas-words';
import type { Scene, SceneLink } from './scene';

const SHOWN = 12;

/** How strong a computed association is, in four steps. */
function Strength({ value }: { value: number }) {
  const lit = Math.max(1, Math.round(value * 4));
  return (
    <span className="memory-strength" title={`强度 ${Math.round(value * 100)}%`}>
      {[0, 1, 2, 3].map((k) => (
        <i key={k} data-on={k < lit ? '' : undefined} />
      ))}
    </span>
  );
}

function Kind({ link }: { link: SceneLink }) {
  if (link.aggregate !== undefined)
    return <em title={`${link.aggregate} 条关联`}>{link.aggregate}</em>;
  if (!link.explicit) return <Strength value={link.strength} />;
  const facet = link.facets.find((one) => one !== 'association');
  return <em className="is-explicit">{facet ? FACET_SHORT[facet] : null}</em>;
}

/** What a memory or a project is joined to, hanging from one heading, the closest first. */
export function Neighbours({
  scene,
  node,
  onSelect,
}: {
  scene: Scene;
  node: number;
  onSelect: (node: number) => void;
}) {
  const near = useMemo(
    () =>
      scene.links
        .filter((link) => link.a === node || link.b === node)
        .map((link) => ({ other: link.a === node ? link.b : link.a, link }))
        .sort(
          (x, y) =>
            Number(y.link.explicit) - Number(x.link.explicit) || y.link.strength - x.link.strength,
        ),
    [scene, node],
  );
  if (!near.length) return null;
  return (
    <section aria-label="相连的记忆">
      <h5 className="setting-rule">
        相连的记忆 <b>{near.length}</b>
      </h5>
      <ul className="memory-branches">
        {near.slice(0, SHOWN).map(({ other, link }, i) => (
          <li key={link.key} style={{ animationDelay: `${80 + i * 26}ms` }}>
            <Branch scene={scene} node={other} onSelect={onSelect}>
              <Kind link={link} />
            </Branch>
          </li>
        ))}
      </ul>
    </section>
  );
}

/** One memory on a branch: its ball and its title. */
export function Branch({
  scene,
  node,
  onSelect,
  children,
}: {
  scene: Scene;
  node: number;
  onSelect: (node: number) => void;
  children?: ReactNode;
}) {
  const entry = scene.nodes[node]?.node;
  if (!entry) return null;
  return (
    <button type="button" className="memory-branch" onClick={() => onSelect(node)}>
      <i aria-hidden="true" data-kind={entry.id.kind} />
      <span title={entry.title}>{entry.title}</span>
      {children}
    </button>
  );
}
