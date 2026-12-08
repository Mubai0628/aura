import type { MemoryValidation } from '@aura/contracts/generated';
import { invalidFileText } from './memory-words';
import { VaultFileRow } from './VaultFileRow';

export function VaultValidation({ result: { valid, invalid } }: { result: MemoryValidation }) {
  return (
    <>
      <p>
        {valid} 条有效{invalid.length ? `，${invalid.length} 个文件无效` : null}
      </p>
      {invalid.length ? (
        <ul className="memory-changes">
          {invalid.map((file) => (
            <VaultFileRow key={file.path} path={file.path} note={invalidFileText(file.reason)} />
          ))}
        </ul>
      ) : null}
    </>
  );
}
