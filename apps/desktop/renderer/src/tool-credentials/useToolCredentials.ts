import { useEffect, useRef, useState } from 'react';
import type {
  CommandInvocationId,
  IpcErrorEnvelope,
  ToolCredentialAuthorityRecordV1,
  ToolCredentialManagementTargetV1,
  ToolCredentialListResultV1,
  ToolCredentialMutationResultV1,
} from '@aura/contracts/generated';
import { isUnconfirmedCommandOutcome } from '../../../shared/ipc-request-failure';
import type { ResultEnvelope } from '../../../shared/aura-api';
import { userMessage } from '../agent-session/user-message';

export function useToolCredentials(
  target: ToolCredentialManagementTargetV1,
  onChanged: () => Promise<void> = async () => undefined,
) {
  const [list, setList] = useState<ToolCredentialListResultV1>();
  const [message, setMessage] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [unknown, setUnknown] = useState(false);
  const receipt = useRef<CommandInvocationId | undefined>(undefined);
  const active = useRef(true);
  const working = useRef(false);
  const generation = useRef(0);
  const key = JSON.stringify(target);
  const readAgain = useRef(() => undefined as Promise<void> | undefined);
  // Read when the dialog opens, and again when the tool's own revision moved.
  useEffect(() => {
    active.current = true;
    const id = generation.current;
    queueMicrotask(() => {
      if (active.current && id === generation.current) void readAgain.current();
    });
    return () => {
      active.current = false;
      generation.current += 1;
    };
  }, [key]);
  const live = (id: number) => active.current && generation.current === id;
  async function read(id: number) {
    const result = await window.aura.v1.listToolCredentials(target);
    if (!live(id)) return;
    if (result.ok) setList(result.value);
    else setMessage('凭据没有读到，请点“重新读取”。');
  }
  /** A refused change (`what`, the action) says why, or that the key is kept. */
  function failure(error: IpcErrorEnvelope, capturesOriginal: boolean, what: string) {
    if (isUnconfirmedCommandOutcome(error)) {
      setUnknown(true);
      const id = error.details.command_invocation_id;
      if (capturesOriginal) {
        receipt.current =
          typeof id === 'string' && /^civ_[0-7][0-9A-HJKMNP-TV-Z]{25}$/u.test(id)
            ? (id as CommandInvocationId)
            : undefined;
      }
      setMessage('结果尚未确认。请点“检查结果”，不要重复提交。');
    } else if (error.category === 'conflict') setMessage('凭据或工具刚有变化，请点“重新读取”。');
    else if (error.code.endsWith('access_denied'))
      setMessage('Windows 拒绝访问凭据；保留原凭据，请检查系统访问条件。');
    else if (error.code.endsWith('cancelled')) setMessage('凭据操作已取消。');
    else setMessage(userMessage(error, `${what}没有完成，凭据保持原样；请点“重新读取”后再试。`));
  }
  function completed(value: ToolCredentialMutationResultV1) {
    setUnknown(false);
    receipt.current = undefined;
    setMessage(
      value.disposition === 'aborted'
        ? '没有保存，凭据保持原样。'
        : value.cleanup_pending
          ? '已保存；旧密钥还没有清理完，请点它的“恢复”。'
          : '已保存。',
    );
  }
  async function run(action: (id: number) => Promise<void>) {
    if (working.current) return;
    working.current = true;
    setBusy(true);
    const id = ++generation.current;
    try {
      await action(id);
    } catch {
      if (live(id)) setMessage('连接未完成；请检查当前状态。');
    } finally {
      working.current = false;
      if (active.current) setBusy(false);
    }
  }
  const refresh = () =>
    run(async (id) => {
      await read(id);
    });
  useEffect(() => {
    readAgain.current = refresh;
  });
  const confirm = () =>
    run(async (id) => {
      if (!receipt.current) {
        setMessage('还查不到原来的操作；确认前请不要重复提交。');
        await read(id);
        return;
      }
      const result = await window.aura.v1.readToolCredentialOutcome({
        target,
        command_invocation_id: receipt.current,
      });
      if (!live(id)) return;
      if (
        result.ok &&
        result.value.result != null &&
        (result.value.state === 'committed' || result.value.state === 'aborted')
      ) {
        completed(result.value.result);
        await read(id);
        await onChanged();
      } else {
        setMessage('原来的操作仍待确认；没有重新提交密钥。');
        await read(id);
      }
    });
  const mutate = async (
    what: string,
    operation: () => Promise<ResultEnvelope<ToolCredentialMutationResultV1>>,
    resolvesOriginal = true,
  ) => {
    let committed = false;
    await run(async (id) => {
      let result: ResultEnvelope<ToolCredentialMutationResultV1>;
      try {
        result = await operation();
      } catch {
        if (live(id)) {
          setUnknown(true);
          setMessage('连接中断，结果尚未确认，请点“检查结果”。');
        }
        return;
      }
      if (!live(id)) return;
      if (result.ok) {
        committed = result.value.disposition === 'committed';
        if (resolvesOriginal) completed(result.value);
        else setMessage('这个凭据已恢复；原来的操作仍待确认，请点“检查结果”。');
        await read(id);
        await onChanged();
      } else failure(result.error, resolvesOriginal, what);
    });
    return committed;
  };
  const create = (name: string, bytes: Uint8Array, allowedOrigins: string[] = []) => {
    if (unknown || working.current) {
      bytes.fill(0);
      return Promise.resolve();
    }
    return mutate('创建凭据', async () => {
      try {
        return await window.aura.v1.createToolCredential(
          {
            target,
            display_name: name.trim(),
            scope: { scope: 'user' },
            allowed_origins: allowedOrigins,
          },
          bytes,
        );
      } finally {
        bytes.fill(0);
      }
    });
  };
  const change = (
    record: ToolCredentialAuthorityRecordV1,
    action: 'rotate' | 'clear' | 'recover',
    bytes?: Uint8Array,
  ) => {
    if ((unknown && action !== 'recover') || working.current) {
      bytes?.fill(0);
      return Promise.resolve();
    }
    const request = {
      target,
      credential_id: record.credential_id,
      expected_row_revision: record.row_revision,
    };
    const what = action === 'rotate' ? '更换密钥' : action === 'clear' ? '清除密钥' : '恢复';
    return mutate(
      what,
      async () => {
        try {
          if (action === 'rotate' && bytes)
            return await window.aura.v1.rotateToolCredential(request, bytes);
          if (action === 'clear') return await window.aura.v1.clearToolCredential(request);
          return await window.aura.v1.recoverToolCredential(request);
        } finally {
          bytes?.fill(0);
        }
      },
      !unknown,
    );
  };
  const origins = (record: ToolCredentialAuthorityRecordV1, allowedOrigins: string[]) => {
    if (unknown || working.current) return Promise.resolve();
    return mutate('修改允许网站', () =>
      window.aura.v1.updateToolCredentialOrigins({
        target,
        credential_id: record.credential_id,
        expected_row_revision: record.row_revision,
        allowed_origins: allowedOrigins,
      }),
    );
  };
  return { list, message, busy, unknown, refresh, confirm, create, change, origins };
}
