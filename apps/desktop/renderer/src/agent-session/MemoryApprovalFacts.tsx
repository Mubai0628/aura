import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { Fact } from './ApprovalFact';

export function MemoryApprovalFacts({ view }: { view: ExecutionApprovalView }) {
  const vault = view.operation.content.resources.find((r) => r.scope_kind === 'memory_vault');
  if (!vault || vault.scope_kind !== 'memory_vault') return null;
  const raw = view.operation.content.action;
  const action = raw && typeof raw === 'object' && !Array.isArray(raw) ? raw : {};
  const titles: string[] = Array.isArray(action.titles)
    ? (action.titles as unknown[]).filter((title): title is string => typeof title === 'string')
    : [];
  const deleting = view.operation.content.capabilities.includes('memory_delete');
  return (
    <>
      <Fact name="记忆库">{vault.scope.kind === 'global' ? '全局记忆' : '当前项目记忆'}</Fact>
      <Fact name="操作">{deleting ? '永久删除记忆文件' : '写入记忆'}</Fact>
      <Fact wide name="标题">
        {titles.length
          ? titles.map((title) => title.slice(0, 200)).join('、')
          : '以本次调用选定的记忆为准'}
      </Fact>
      <Fact name="记录">{deleting ? '只留哈希和标题' : null}</Fact>
    </>
  );
}
