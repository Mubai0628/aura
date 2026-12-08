import { ValueRow } from '../ui/SettingRow';
import { useThemePlugins, type ThemeOption } from './theme-plugins';

/** Aura's own theme or a ready plugin's. A chosen theme that cannot be used now stays shown. */
export function ThemeChoice({
  chosen,
  disabled,
  onChoose,
}: {
  chosen: string | null | undefined;
  disabled: boolean;
  onChoose: (name: string | null) => void;
}) {
  const themes = useThemePlugins();
  const options: ThemeOption[] = [{ name: null, title: 'Aura 默认' }, ...(themes ?? [])];
  if (chosen && !options.some((option) => option.name === chosen))
    options.push({ name: chosen, title: themes ? `${chosen}（现在不能用）` : chosen });
  return (
    <ValueRow name="主题" hint="插件带来的主题也列在这里">
      <select
        aria-label="主题"
        className="small-field"
        disabled={disabled}
        value={chosen ?? ''}
        onChange={(event) => onChoose(event.target.value || null)}
      >
        {options.map((option) => (
          <option key={option.name ?? ''} value={option.name ?? ''}>
            {option.title}
          </option>
        ))}
      </select>
    </ValueRow>
  );
}
