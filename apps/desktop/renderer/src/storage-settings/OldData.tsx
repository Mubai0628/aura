import { useCallback, useEffect, useState } from 'react';
import type { OldDataEntry, OldDataKind, OldDataRemoval } from '@aura/contracts/generated';

import { ToolIcon } from '../tool-icon';
import { shortDay } from '../ui/dates';
import { Item, Items } from '../ui/Items';
import { GroupName, PageAlert } from '../ui/SettingsPage';
import { Stone } from '../ui/Stone';
import { Ask, Wipe } from '../ui/Wipe';
import { oldDataNotRemoved } from './storage-words';
import { storage } from './bridge';
import { size } from './size';

const KIND_NAMES: Record<OldDataKind, string> = {
  early_layout: '早期版本的数据',
  namespace: '旧安装的数据',
  unfinished: '没删完的旧数据',
};

/** What a row calls an item: a namespace's by the start of its folder name. */
function oldDataName(item: OldDataEntry): string {
  const short = item.kind === 'namespace' ? item.id.replace(/^namespace-/u, '').slice(0, 8) : '';
  return short ? `${KIND_NAMES[item.kind]} ${short}` : KIND_NAMES[item.kind];
}

/** What a removal did, one line each for what could not go. */
function outcome(removal: OldDataRemoval, items: OldDataEntry[]): string[] {
  const name = (id: string) => {
    const item = items.find((candidate) => candidate.id === id);
    return item ? oldDataName(item) : id;
  };
  return [
    ...removal.in_use.map((id) => `${name(id)} 正在使用，没有删`),
    ...removal.failed.map((failure) => `${name(failure.id)} 没删完：${failure.reason}`),
  ];
}

/**
 * 设置 → 存储 → 旧数据: what older versions and other installations left and nothing uses,
 * each with its size, the day it last changed and its folders; the ticked ones go after one
 * confirmation. Absent while there is none.
 */
export function OldData({ coreReady }: { coreReady: boolean }) {
  const [items, setItems] = useState<OldDataEntry[]>();
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [confirming, setConfirming] = useState(false);
  const [removing, setRemoving] = useState(false);
  const [notes, setNotes] = useState<string[]>([]);
  const [failure, setFailure] = useState<string>();

  const show = useCallback((next: OldDataEntry[], ticked: boolean) => {
    setItems(next);
    setPicked(new Set(ticked ? next.map((item) => item.id) : []));
  }, []);

  useEffect(() => {
    const api = storage();
    if (!coreReady || api === undefined) return;
    let live = true;
    void api
      .oldData()
      .then((result) => {
        if (live && result.ok) show(result.value.items, true);
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [coreReady, show]);

  if (!items || items.length === 0) {
    return notes.length > 0 ? (
      <p className="page-note" role="status">
        {notes.join('；')}
      </p>
    ) : null;
  }
  const chosen = items.filter((item) => picked.has(item.id));
  const total = chosen.reduce((sum, item) => sum + item.bytes, 0);

  const remove = async () => {
    const api = storage();
    if (api === undefined) return;
    setRemoving(true);
    try {
      const result = await api.removeOldData({ ids: chosen.map((item) => item.id) });
      if (result.ok) {
        setFailure(undefined);
        setNotes(outcome(result.value, items));
        show(result.value.items, false);
      } else {
        setFailure(oldDataNotRemoved(result.error));
      }
    } catch (reason) {
      setFailure(oldDataNotRemoved(reason));
    } finally {
      setRemoving(false);
      setConfirming(false);
    }
  };

  const toggle = (id: string, on: boolean) => {
    const next = new Set(picked);
    if (on) next.add(id);
    else next.delete(id);
    setPicked(next);
  };

  return (
    <section aria-label="旧数据">
      <Wipe
        over={confirming}
        other={
          <Ask
            busy={removing}
            question={`删除 ${chosen.length} 项旧数据（${size(total)}）？不能恢复`}
            yes="删除"
            onNo={() => setConfirming(false)}
            onYes={() => void remove()}
          />
        }
      >
        <GroupName name="旧数据" count={items.length}>
          <Stone
            disabled={removing || chosen.length === 0}
            label="删除选中的旧数据"
            tip="删除选中"
            tone="danger"
            onClick={() => setConfirming(true)}
          >
            <ToolIcon name="trash" size={16} />
          </Stone>
        </GroupName>
      </Wipe>
      <Items>
        {items.map((item) => (
          <Item
            code
            key={item.id}
            about={item.paths.join('\n')}
            label={oldDataName(item)}
            lead={
              <input
                aria-label={oldDataName(item)}
                checked={picked.has(item.id)}
                disabled={removing}
                onChange={(event) => toggle(item.id, event.target.checked)}
                type="checkbox"
              />
            }
            name={oldDataName(item)}
            value={item.paths.join('；')}
            tags={
              <>
                {item.modified_at ? (
                  <span className="setting-value">{shortDay(item.modified_at)}</span>
                ) : null}
                <span className="tag">{size(item.bytes)}</span>
              </>
            }
          />
        ))}
      </Items>
      {notes.length > 0 ? (
        <p className="page-note" role="status">
          {notes.join('；')}
        </p>
      ) : null}
      {failure === undefined ? null : <PageAlert>{failure}</PageAlert>}
    </section>
  );
}
