import { useEffect, useState } from 'react';
import type { GraphExplanation } from '@aura/contracts/generated';
import { AppIcon } from '../app-icons';
import { ToolIcon } from '../tool-icon';
import { Stone } from '../ui/Stone';
import { FACET_LABEL } from './canvas-words';
import { InspectorCard, PlaceActions, Waiting, type InspectorProps } from './inspector';
import { LinkExplanation } from './LinkExplanation';
import { Branch, Neighbours } from './Neighbours';
import { NoteCard } from './NoteCard';

/** Details of the selected memory, project or line; nothing while nothing is selected. */
export function MemoryInspector(
  props: InspectorProps & {
    readonly selected: number | undefined;
    readonly selectedLink: number | undefined;
  },
) {
  const { scene, selected, selectedLink } = props;
  if (selectedLink !== undefined && scene.links[selectedLink])
    return <LinkCard key={scene.links[selectedLink].key} {...props} link={selectedLink} />;
  if (selected === undefined || !scene.nodes[selected]) return null;
  return scene.nodes[selected]!.node.id.kind === 'workspace' ? (
    <ProjectCard key={scene.nodes[selected]!.key} {...props} node={selected} />
  ) : (
    <NoteCard key={scene.nodes[selected]!.key} {...props} node={selected} />
  );
}

function ProjectCard(props: InspectorProps & { node: number }) {
  const { node: project } = props.scene.nodes[props.node]!;
  if (project.id.kind !== 'workspace') return null;
  const workspace = project.id.workspace_id;
  return (
    <InspectorCard
      label="项目"
      title={project.title}
      about={project.offline ? '项目 · 不可用' : '项目'}
      onClose={props.onClose}
      actions={
        <>
          <PlaceActions {...props} />
          {project.offline ? null : (
            <Stone
              label="进入项目记忆"
              tip="进入项目"
              side="below"
              tone="ink"
              onClick={() => props.onEnterProject(workspace, project.title)}
            >
              <AppIcon name="arrow-right" />
            </Stone>
          )}
        </>
      }
    >
      {project.offline ? (
        <p role="status">
          项目文件夹找不到了。请在左侧栏为这个项目选择新位置，之后可以查看它的记忆。
        </p>
      ) : null}
      <Neighbours scene={props.scene} node={props.node} onSelect={props.onSelect} />
    </InspectorCard>
  );
}

function LinkCard(props: InspectorProps & { link: number }) {
  const { scene, state, memory, link: index, failure, onRefresh } = props;
  const link = scene.links[index]!;
  const facet = link.facets.includes('association') ? 'association' : link.facets[0]!;
  const linkFacetKey = `${link.key}|${facet}`;
  const key = `${link.key}|${link.link.endpoint_hashes?.join('|') ?? ''}|${facet}`;
  const [explanation, setExplanation] = useState<{
    readonly linkFacetKey: string;
    readonly key: string;
    readonly value?: GraphExplanation;
    readonly error?: string;
  }>();
  const session = state?.session;
  const revision = state?.revision;
  useEffect(() => {
    if (!session || !revision) return;
    let disposed = false;
    memory
      .call('memory.canvas.explain', {
        session,
        graph_revision: revision,
        link: link.link.id,
        facet,
      })
      .then((value) => {
        if (!disposed) setExplanation({ linkFacetKey, key, value });
      })
      .catch((cause: unknown) => {
        if (disposed) return;
        setExplanation((prev) => {
          if (prev?.linkFacetKey === linkFacetKey && prev.value) {
            onRefresh();
            return prev;
          }
          return {
            linkFacetKey,
            key,
            error: failure(cause, '关联依据读取失败，请刷新后重试。'),
          };
        });
      });
    return () => {
      disposed = true;
    };
    // The explanation follows the pair's content, not every graph revision.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, session?.subscription_id]);
  const current = explanation?.linkFacetKey === linkFacetKey ? explanation : undefined;
  const titles = [
    scene.nodes[link.a]?.node.title ?? '',
    scene.nodes[link.b]?.node.title ?? '',
  ] as const;
  return (
    <InspectorCard
      label="关联依据"
      title={link.facets.map((f) => FACET_LABEL[f]).join('、')}
      about={link.automatic ? `强度 ${Math.round(link.strength * 100)}%` : '笔记里写明'}
      onClose={props.onClose}
      actions={
        <>
          {link.automatic ? (
            <Stone
              label="隐藏这条线"
              tip="隐藏"
              side="below"
              disabled={props.busy}
              onClick={() => props.onHide(index)}
            >
              <AppIcon name="eye-off" />
            </Stone>
          ) : null}
          {link.wikilink ? (
            <Stone
              label="删除这条手动连线"
              tip="删除"
              side="below"
              tone="danger"
              disabled={props.busy}
              onClick={() => props.onRemoveLink(index)}
            >
              <ToolIcon name="trash" size={16} />
            </Stone>
          ) : null}
        </>
      }
    >
      <ul className="memory-branches is-pair">
        {[link.a, link.b].map((end) => (
          <li key={end}>
            <Branch scene={scene} node={end} onSelect={props.onSelect} />
          </li>
        ))}
      </ul>
      {current?.value ? (
        <LinkExplanation explanation={current.value} titles={titles} />
      ) : current?.error ? (
        <p role="alert">{current.error}</p>
      ) : (
        <Waiting />
      )}
    </InspectorCard>
  );
}
