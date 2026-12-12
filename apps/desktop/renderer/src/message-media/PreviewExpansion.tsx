import { AppIcon } from '../app-icons';
import type { usePreviewExpansion } from './usePreviewExpansion';

export function ExpansionButton({ preview }: { preview: ReturnType<typeof usePreviewExpansion> }) {
  return (
    <button
      className="icon-button"
      type="button"
      onClick={preview.toggle}
      title={preview.label}
      aria-label={preview.label}
      aria-pressed={preview.expanded}
    >
      <AppIcon key={preview.label} name={preview.expanded ? 'shrink' : 'expand'} />
    </button>
  );
}
