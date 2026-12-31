import { useSettingsLeave } from '../ui/setting-drafts';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type {
  GraphNodeId,
  GraphOpenRequest,
  GraphTag,
  MemorySettingsSnapshot,
  WorkspaceId,
} from '@aura/contracts/generated';
import { ConfirmationDialog } from '../ConfirmationDialog';
import { userMessage } from '../agent-session/user-message';
import { failureOf } from '../memory-settings/memory-words';
import { SemanticSettings } from '../memory-settings/SemanticSettings';
import type { useMemory } from '../memory-settings/useMemory';
import { VaultCard } from '../memory-settings/VaultCard';
import type { MenuEntry } from '../ui/ContextMenu';
import { useUiSettings } from '../ui-settings-store';
import { useContextMenu } from '../ui/useContextMenu';
import { nodeKey } from './graph-store';
import { MemoryCanvas, type CanvasCommand, type CanvasTarget } from './MemoryCanvas';
import { MemoryGear } from './MemoryGear';
import { MemoryInspector } from './MemoryInspector';
import { MemoryList } from './MemoryList';
import { CanvasFilters } from './CanvasFilters';
import { CanvasTools, CanvasZoom } from './CanvasTools';
import { FACET_LABEL } from './canvas-words';
import { activeFilters, toFilter } from './filters';
import { ForgottenNotes } from './ForgottenNotes';
import { GeneralSettings } from './GeneralSettings';
import { HiddenLines } from './HiddenLines';
import { keepPageState, pageState, usePageState, type CanvasProject } from './page-state';
import { buildScene, titleCursor, emptyScene, type SceneNode } from './scene';
import { SettingsDrawer } from './SettingsDrawer';
import { useCanvasActions } from './useCanvasActions';
import { useLiveSettings } from './useLiveSettings';
import { useMemoryGraph } from './useMemoryGraph';
import { usePassage } from './usePassage';
import './memory-page.css';
import './memory-cards.css';
import './memory-drawer.css';

/** The card for what is selected, with the gaps beside it, in CSS pixels. */
const CARD_WIDTH = 364;

type Memory = ReturnType<typeof useMemory>;

/**
 * The memory page: every memory on one pixel canvas that fills it. The Vault in view, the tools,
 * the details of what is selected and the settings behind the gear float over its edges.
 */
export function MemoryPage({
  memory,
  coreReady,
  project,
  onProject,
  save,
}: {
  memory: Memory;
  coreReady: boolean;
  project: CanvasProject | undefined;
  onProject: (project: CanvasProject | undefined) => void;
  save: (settings: MemorySettingsSnapshot['settings']) => Promise<boolean>;
}) {
  const view = project?.id;
  const place = view ?? 'global';
  const [filters, setFilters] = usePageState('filters');
  const [search, setSearch] = usePageState('search');
  const [layout, setLayout] = usePageState('layout');
  const [selectedKey, setSelectedKey] = usePageState('selected');
  const [selectedLinkKey, setSelectedLinkKey] = usePageState('selectedLink');
  const [panel, setPanel] = usePageState('panel');
  const [drawer, setDrawer] = usePageState('drawer');
  const leave = useSettingsLeave();
  const [drawerPage, setDrawerPage] = usePageState('drawerPage');
  const [command, setCommand] = useState<CanvasCommand>();
  const [linkSource, setLinkSource] = useState<string>();
  const [listVersion, setListVersion] = useState(0);
  const [forgetKey, setForgetKey] = useState<string>();
  const [hover, setHover] = useState<{ key: string; x: number; y: number }>();
  const [clipped, setClipped] = useState(false);
  const menu = useContextMenu();
  const lively = useUiSettings().settings.memory_entrance ?? true;
  const { canvasRef, layerRef, enterAfter, enterBall, leaveBall } = usePassage(lively);
  const live = useLiveSettings(memory.settings, memory.busy, save);

  const call = coreReady ? memory.call : undefined;
  const request = useMemo<GraphOpenRequest | undefined>(
    () => (coreReady ? { workspace_id: view ?? null, filter: toFilter(filters, view) } : undefined),
    [coreReady, view, filters],
  );
  const graph = useMemoryGraph(call, request);
  const state = graph.state;
  const scene = useMemo(() => (state ? buildScene(state) : emptyScene()), [state]);
  const linkIndex = useMemo(() => new Map(scene.links.map((link, i) => [link.key, i])), [scene]);
  const selected = selectedKey === undefined ? undefined : scene.index.get(selectedKey);
  const selectedLink = selectedLinkKey === undefined ? undefined : linkIndex.get(selectedLinkKey);
  if (linkSource !== undefined && !scene.index.has(linkSource)) setLinkSource(undefined);
  useEffect(() => {
    if (linkSource === undefined) return;
    const cancel = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setLinkSource(undefined);
    };
    window.addEventListener('keydown', cancel);
    return () => window.removeEventListener('keydown', cancel);
  }, [linkSource]);

  const failure = useCallback(
    (cause: unknown, fallback: string) => userMessage(failureOf(cause), fallback),
    [],
  );
  const ownerPolicy =
    memory.settings?.settings.native_association?.cross_vault_link_owner ?? 'project';
  const actions = useCanvasActions(call, graph, scene, place, ownerPolicy, failure);
  const hasPlaced = useMemo(() => scene.nodes.some((entry) => entry.placed), [scene]);
  const fitAfterResetRef = useRef<number | undefined>(undefined);
  useEffect(() => {
    if (fitAfterResetRef.current === undefined || scene.version === fitAfterResetRef.current)
      return;
    fitAfterResetRef.current = undefined;
    if (layout !== 'canvas') return;
    const frame = requestAnimationFrame(() => setCommand({ kind: 'fit' }));
    return () => cancelAnimationFrame(frame);
  }, [scene.version, layout]);
  const resetPositions = async () => {
    const versionBefore = scene.version;
    const done = await actions.resetPositions();
    if (done && layout === 'canvas') fitAfterResetRef.current = versionBefore;
  };
  const resetCanvasInput = () => {
    setLinkSource(undefined);
    setCommand(undefined);
    setHover(undefined);
    setClipped(false);
    actions.dismiss();
  };
  const changeLayout = (next: 'canvas' | 'list') => {
    resetCanvasInput();
    setLayout(next);
  };

  // The tags on the notes in view; the chosen one stays listed, as Core named it, so it can be
  // seen and cleared after it leaves the view.
  const tags = useMemo(() => {
    const found = new Map<string, GraphTag>();
    for (const entry of scene.nodes)
      for (const tag of entry.node.tags ?? []) found.set(tag.id, tag);
    if (filters.tag && !found.has(filters.tag.id)) found.set(filters.tag.id, filters.tag);
    return [...found.values()].sort((a, b) => a.label.localeCompare(b.label));
  }, [scene, filters.tag]);

  const matches = useMemo(() => {
    const words = search.trim().toLowerCase().split(/\s+/u).filter(Boolean);
    if (!words.length) return undefined;
    const found = new Set<number>();
    scene.nodes.forEach((entry, i) => {
      const node = entry.node;
      const text = [
        node.title,
        node.path ?? '',
        node.category ?? '',
        ...(node.tags ?? []).map((t) => t.label),
      ]
        .join(' ')
        .toLowerCase();
      if (words.every((word) => text.includes(word))) found.add(i);
    });
    return found;
  }, [scene, search]);

  const categories = useMemo(
    () =>
      [
        ...new Set(scene.nodes.map((entry) => entry.node.category).filter((c): c is string => !!c)),
      ].sort(),
    [scene],
  );

  const select = useCallback(
    (i: number | undefined) => {
      setSelectedLinkKey(undefined);
      setSelectedKey(i === undefined ? undefined : scene.nodes[i]?.key);
    },
    [scene, setSelectedKey, setSelectedLinkKey],
  );

  const enterProject = (workspace: WorkspaceId, title: string) => {
    enterBall(nodeKey({ kind: 'workspace', workspace_id: workspace }));
    resetCanvasInput();
    onProject({ id: workspace, title });
    setSelectedKey(undefined);
    setSelectedLinkKey(undefined);
    setFilters((current) => ({ ...current, scope: 'all' }));
  };

  const leaveProject = () => {
    leaveBall();
    resetCanvasInput();
    onProject(undefined);
    setSelectedKey(undefined);
    setSelectedLinkKey(undefined);
  };

  // The project the page was left in may have gone since.
  const reopening = useRef(project !== undefined);
  useEffect(() => {
    if (!reopening.current || (!state && !graph.error)) return;
    reopening.current = false;
    if (state) return;
    onProject(undefined);
    setSelectedKey(undefined);
    setSelectedLinkKey(undefined);
  }, [state, graph.error, onProject, setSelectedKey, setSelectedLinkKey]);

  const workspaceOf = (id: GraphNodeId) => (id.kind === 'workspace' ? id.workspace_id : undefined);

  const selectLink = (i: number | undefined) => {
    const link = i === undefined ? undefined : scene.links[i];
    // A summary line stands for a project's associations; following it opens that project.
    if (link?.aggregate !== undefined) {
      const end = workspaceOf(link.link.id.a) !== undefined ? link.a : link.b;
      const target = scene.nodes[end]?.node;
      if (target?.id.kind === 'workspace' && !target.offline)
        enterProject(target.id.workspace_id, target.title);
      return;
    }
    setSelectedKey(undefined);
    setSelectedLinkKey(link?.key);
  };

  const activate = (i: number) => {
    const node = scene.nodes[i]?.node;
    if (!node) return;
    if (node.id.kind === 'workspace') {
      if (!node.offline) enterProject(node.id.workspace_id, node.title);
      return;
    }
    select(i);
  };

  const nextMatch = useMemo(() => titleCursor(scene, matches), [scene, matches]);
  const searchNext = () => {
    const next = nextMatch(selected);
    if (next === undefined) return;
    select(next);
    if (layout === 'canvas') setCommand({ kind: 'focus', key: scene.nodes[next]!.key });
  };

  const changedLists = async (work: Promise<void>) => {
    await work;
    setListVersion((n) => n + 1);
  };
  const hide = (i: number) => {
    void changedLists(actions.hide(i));
    setSelectedLinkKey(undefined);
  };
  const removeLink = (i: number) => {
    void actions.unlink(i);
    setSelectedLinkKey(undefined);
  };
  const undo = () => void changedLists(actions.undo());
  const forgetting = forgetKey === undefined ? undefined : scene.index.get(forgetKey);
  const askForget = (i: number) => setForgetKey(scene.nodes[i]?.key);
  // Keep the selection key so undo can reopen the restored memory.
  const forget = async (i: number) => {
    await changedLists(actions.forget(i));
    setForgetKey(undefined);
  };
  const startLink = (i: number) => {
    const entry = scene.nodes[i];
    if (!entry || entry.node.id.kind === 'workspace') return;
    setLayout('canvas');
    setLinkSource(entry.key);
  };

  const placing = ({ placed, fixed }: SceneNode, i: number): MenuEntry[] => [
    {
      label: fixed ? '取消固定位置' : '固定位置',
      ...(fixed ? {} : { note: '拖动相连的记忆时它不动' }),
      run: () => void actions.fix(i, !fixed),
    },
    ...(placed ? [{ label: '放回自动位置', run: () => void actions.putBack(i) }] : []),
  ];

  const contextMenu = (target: CanvasTarget, x: number, y: number) => {
    const entries: MenuEntry[] = [];
    const node = target.node === undefined ? undefined : scene.nodes[target.node];
    const link = target.link === undefined ? undefined : scene.links[target.link];
    if (node && node.node.id.kind === 'workspace') {
      const workspace = node.node.id.workspace_id;
      entries.push({
        label: '进入项目记忆',
        disabled: node.node.offline,
        ...(node.node.offline ? { note: '项目文件夹找不到了' } : {}),
        run: () => enterProject(workspace, node.node.title),
      });
      if (target.node !== undefined) entries.push(...placing(node, target.node));
    } else if (node && target.node !== undefined) {
      const i = target.node;
      entries.push({ label: '查看详情', run: () => select(i) });
      entries.push({ label: '连线到另一条记忆', run: () => startLink(i) });
      entries.push(...placing(node, i));
      entries.push({
        label: '遗忘这条记忆',
        note: '可撤销或在设置里恢复',
        run: () => askForget(i),
      });
    } else if (link && target.link !== undefined) {
      const i = target.link;
      entries.push({ label: '查看关联依据', run: () => selectLink(i) });
      if (link.automatic)
        entries.push({ label: '隐藏这条线', note: '可在设置里恢复', run: () => hide(i) });
      if (link.wikilink) entries.push({ label: '删除这条手动连线', run: () => removeLink(i) });
    } else {
      entries.push({ label: '显示全部记忆', run: () => setCommand({ kind: 'fit' }) });
      if (hasPlaced) entries.push({ label: '重置位置', run: () => void resetPositions() });
    }
    if (actions.canUndo) entries.push('separator', { label: '撤销', run: undo });
    menu.openAt(x, y, node?.node.title ?? (link ? '关联' : '记忆画布'), entries);
  };

  const hovered = hover ? scene.links[linkIndex.get(hover.key) ?? -1] : undefined;
  const titleOf = (id: GraphNodeId) => {
    const i = scene.index.get(nodeKey(id));
    return i === undefined ? undefined : scene.nodes[i]?.node.title;
  };

  // Every Vault reports it, but one evaluation day serves them all.
  const weightDay = memory.snapshot?.vaults.find(
    (vault) => vault.weight_day_recovery,
  )?.weight_day_recovery;
  const inspecting = selectedLink !== undefined || selected !== undefined;

  return (
    <div
      className="memory-page memory-stage"
      data-layout={layout}
      data-lively={lively ? '' : undefined}
      aria-busy={graph.loading ? true : undefined}
    >
      <div ref={layerRef} className="memory-passage" aria-hidden="true" />
      {layout === 'canvas' ? (
        <MemoryCanvas
          key={place}
          handle={canvasRef}
          entrance={lively}
          enterAfter={enterAfter}
          loading={graph.loading}
          onInput={graph.interact}
          scene={scene}
          label={view ? '项目记忆画布' : '记忆画布'}
          selected={selected}
          chosen={selectedKey}
          selectedLink={selectedLink}
          matches={matches}
          command={command}
          onCommandHandled={(handled) =>
            setCommand((current) => (current === handled ? undefined : current))
          }
          linkSource={linkSource}
          onLinkSource={setLinkSource}
          onSelect={select}
          onSelectLink={selectLink}
          onActivate={activate}
          onPlace={actions.place}
          onLink={(from, to) => void actions.link(from, to)}
          onRemoveLink={removeLink}
          onHideLink={hide}
          onUndo={undo}
          onHoverLink={(link, x, y) => {
            const key = link === undefined ? undefined : scene.links[link]?.key;
            setHover(key === undefined ? undefined : { key, x, y });
          }}
          onContextMenu={contextMenu}
          onClipped={setClipped}
          covered={inspecting ? CARD_WIDTH : 0}
          looking={pageState().looking[place]}
          onLooking={(looking) =>
            keepPageState({ looking: { ...pageState().looking, [place]: looking } })
          }
        />
      ) : null}
      <div className="memory-left">
        <aside className="memory-vault-side" aria-label="Vault 管理">
          <VaultCard
            key={place}
            vault={memory.snapshot?.vaults.find(
              (vault) => vault.scope === (view ? 'project' : 'global'),
            )}
            workspaceId={view}
            name={project?.title ?? '全局记忆'}
            onBack={view ? leaveProject : undefined}
            state={memory}
          />
          {weightDay ? (
            <section className="memory-notice memory-card" role="alert" aria-label="权重评价日">
              <p>{weightDay.message}</p>
              {weightDay.backup_path ? (
                <p>
                  保留的原文件：<code>{weightDay.backup_path}</code>
                </p>
              ) : null}
            </section>
          ) : null}
        </aside>
        {layout === 'list' ? (
          <MemoryList
            key={place}
            place={place}
            scene={scene}
            selected={selected}
            matches={matches}
            onSelect={select}
            onActivate={activate}
          />
        ) : null}
      </div>
      <div className="memory-right">
        <CanvasTools
          search={search}
          onSearch={setSearch}
          onSearchNext={searchNext}
          matchCount={matches?.size}
          filterCount={activeFilters(filters, view)}
          filters={(id) => (
            <CanvasFilters
              id={id}
              view={view}
              filters={filters}
              onFilters={setFilters}
              tags={tags}
              expiredTag={graph.expiredTag}
              categories={categories}
            />
          )}
          panel={panel}
          onPanel={setPanel}
          layout={layout}
          onLayout={changeLayout}
          canReset={hasPlaced}
          onReset={() => void resetPositions()}
          canUndo={actions.canUndo}
          onUndo={undo}
          busy={actions.busy}
        />
        <MemoryInspector
          scene={scene}
          state={state}
          memory={memory}
          selected={selected}
          selectedLink={selectedLink}
          busy={actions.busy}
          failure={failure}
          onClose={() => select(undefined)}
          onSelect={(i) => {
            select(i);
            const key = scene.nodes[i]?.key;
            if (layout === 'canvas' && key !== undefined) setCommand({ kind: 'focus', key });
          }}
          onEnterProject={enterProject}
          onLinkFrom={startLink}
          onFix={(i, fixed) => void actions.fix(i, fixed)}
          onPutBack={(i) => void actions.putBack(i)}
          onForget={askForget}
          onHide={hide}
          onRemoveLink={removeLink}
          onRefresh={graph.refresh}
        />
      </div>
      <div className="memory-stage-status">
        {graph.loading && !graph.error ? (
          <p role="status" className={state ? undefined : 'memory-waiting'}>
            {state?.provisional
              ? `已先画出记忆，其余的线还在读取（${Math.floor(
                  (state.provisional.received / Math.max(1, state.provisional.expected)) * 100,
                )}%）；读完前不能编辑`
              : '正在打开记忆画布…'}
          </p>
        ) : null}
        {state?.pending && !graph.loading ? (
          <p role="status">关联还在计算，部分线和圆待更新</p>
        ) : null}
        {state?.positionsUnavailable ? <p role="status">{state.positionsUnavailable}</p> : null}
        {!graph.loading && state && !state.pending && !scene.nodes.length ? (
          <p role="status">
            {activeFilters(filters, view) ? '没有符合筛选的记忆。' : '还没有记忆。'}
          </p>
        ) : null}
        {graph.error ? <p role="alert">{graph.error}</p> : null}
        {graph.expiredTag ? (
          <button
            type="button"
            className="button"
            onClick={() => setFilters((current) => ({ ...current, tag: null }))}
          >
            清除标签筛选
          </button>
        ) : null}
        {actions.error ? <p role="alert">{actions.error}</p> : null}
        {actions.message ? <p role="status">{actions.message}</p> : null}
        {memory.error ? <p role="alert">{memory.error}</p> : null}
        {memory.message ? <p role="status">{memory.message}</p> : null}
        {clipped && layout === 'canvas' ? (
          <p role="status">已缩到最小，仍有记忆在视野外，可以拖动查看</p>
        ) : null}
      </div>
      {hovered ? (
        <div
          className="memory-tooltip"
          style={{ left: hover!.x + 12, top: hover!.y + 12 }}
          role="tooltip"
        >
          {hovered.aggregate !== undefined
            ? `与这个项目有 ${hovered.aggregate} 条关联，点击进入`
            : hovered.facets.map((facet) => FACET_LABEL[facet]).join('、')}
          {hovered.automatic ? ` · 强度 ${Math.round(hovered.strength * 100)}%` : ''}
        </div>
      ) : null}
      <div className="memory-corner">
        {layout === 'canvas' ? (
          <CanvasZoom
            onZoom={(factor) => setCommand({ kind: 'zoom', factor })}
            onFit={() => setCommand({ kind: 'fit' })}
          />
        ) : null}
        <MemoryGear
          open={drawer}
          onToggle={() => (drawer ? leave(() => setDrawer(false)) : setDrawer(true))}
        />
      </div>
      <SettingsDrawer
        open={drawer}
        page={drawerPage}
        onPage={(page) => {
          if (page !== drawerPage) leave(() => setDrawerPage(page));
        }}
        place={place}
      >
        {drawerPage === 'general' && memory.settings && live ? (
          <GeneralSettings snapshot={memory.settings} live={live} />
        ) : null}
        {drawerPage === 'vectors' && memory.settings ? (
          <SemanticSettings
            snapshot={memory.settings}
            vaults={memory.snapshot?.vaults ?? []}
            workspaceId={view}
            call={memory.call}
            act={memory.act}
            reload={memory.reload}
            save={save}
            busy={memory.busy}
          />
        ) : null}
        {drawerPage === 'hidden' ? (
          <HiddenLines
            call={call}
            workspaceId={view}
            titleOf={titleOf}
            onRestore={actions.restore}
            version={listVersion}
          />
        ) : null}
        {drawerPage === 'forgotten' ? (
          <ForgottenNotes
            call={call}
            workspaceId={view}
            failure={failure}
            onRecall={(notes) =>
              actions.recall(
                view
                  ? { scope: 'project', workspace_id: view }
                  : { scope: 'global', workspace_id: null },
                notes,
              )
            }
            version={listVersion}
          />
        ) : null}
      </SettingsDrawer>
      {menu.menu}
      {forgetting !== undefined && scene.nodes[forgetting] ? (
        <ConfirmationDialog
          busy={actions.busy}
          confirmLabel="遗忘"
          description={`遗忘后，“${scene.nodes[forgetting]!.node.title}”不再被召回或搜到，也不显示在画布上。文件仍留在 Vault 里，正文不变。`}
          details={<p>可以按 Ctrl+Z 撤销，或在设置的“遗忘记忆”里恢复。</p>}
          onCancel={() => setForgetKey(undefined)}
          onConfirm={() => void forget(forgetting)}
          title="遗忘这条记忆？"
          titleId="memory-forget-title"
        />
      ) : null}
    </div>
  );
}
