import type { GraphFacet, GraphNode, GraphWeight } from '@aura/contracts/generated';
import { shortDay } from '../ui/dates';

export const FACET_LABEL: Record<GraphFacet, string> = {
  association: 'Aura 算出的关联',
  wikilink: '手动连线（wikilink）',
  changed_statement: '改变了说法',
  related: '旧笔记里的相关',
  supersedes: '旧笔记里的取代',
  conflicts: '旧笔记里的冲突',
};

/** The same at the end of a memory's row. */
export const FACET_SHORT: Record<GraphFacet, string> = {
  association: '关联',
  wikilink: '手动',
  changed_statement: '改说法',
  related: '相关',
  supersedes: '取代',
  conflicts: '冲突',
};

export const STATUS_LABEL: Record<string, string> = {
  active: '活动',
  conflicted: '冲突',
  superseded: '已取代',
  archived: '已归档',
  forgotten: '已遗忘',
};

/** One line under a memory's title: scope, state, standing and its association count. */
export function nodeSummary(node: GraphNode): string {
  if (node.id.kind === 'workspace') return node.offline ? '项目 · 不可用' : '项目';
  const parts = [node.id.kind === 'global' ? '全局' : '项目'];
  if (node.status && node.status !== 'active') parts.push(STATUS_LABEL[node.status] ?? node.status);
  if (node.standing) parts.push('常驻');
  if (node.dimmed) parts.push('相连的全局记忆');
  parts.push(`关联 ${node.neighbors_total}`);
  if (node.pending) parts.push('待更新');
  return parts.join(' · ');
}

/** A memory's line on its own card: its associations and its switch are shown further down. */
export function noteAbout(node: GraphNode, updated: string | undefined): string {
  const parts = [node.id.kind === 'global' ? '全局' : '项目'];
  if (node.status && node.status !== 'active') parts.push(STATUS_LABEL[node.status] ?? node.status);
  if (updated) parts.push(shortDay(updated));
  if (node.pending) parts.push('待更新');
  return parts.join(' · ');
}

/** Why a memory weighs what it does, in the user's words. */
export function weightReasons(weight: GraphWeight | null | undefined): string[] {
  if (!weight) return [];
  const reasons = [`连线 ${weight.reference_neighbors} 条`];
  if (weight.archived_sources) reasons.push(`来源会话已归档 ${weight.archived_sources} 个`);
  if (weight.unknown_sources) reasons.push(`来源状态未知 ${weight.unknown_sources} 个`);
  if (weight.statement_factor < 1) reasons.push('有更新的说法');
  if (weight.effective_recall_days) reasons.push(`近期被召回 ${weight.effective_recall_days} 天`);
  if (weight.usage_history_missing) reasons.push('还没有召回记录');
  return reasons;
}
