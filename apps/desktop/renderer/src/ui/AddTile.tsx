import { useState, type FormEvent } from 'react';
import { AppIcon } from '../app-icons';
import { Tile } from './SettingsPage';
import { Stone } from './Stone';

/** A small card that is a list: one line to add to it, and its entries, each one removable. */
export function AddTile({
  name,
  such,
  field = `添加到${name}`,
  items,
  disabled,
  onAdd,
  onRemove,
}: {
  name: string;
  /** What an entry looks like, in the empty field. */
  such?: string | undefined;
  field?: string | undefined;
  items: readonly { readonly id: string; readonly name: string }[];
  disabled: boolean;
  /** Answers whether it was added; what was typed stays until it is. */
  onAdd?: ((text: string) => Promise<boolean>) | undefined;
  onRemove: (id: string) => void;
}) {
  const [draft, setDraft] = useState('');
  const text = draft.trim();
  const add = (event: FormEvent) => {
    event.preventDefault();
    if (text)
      void onAdd?.(text).then((added) => {
        if (added) setDraft('');
      });
  };
  return (
    <Tile className="add-tile" count={items.length} name={name}>
      {onAdd ? (
        <form className="setting-row" onSubmit={add}>
          <input
            aria-label={field}
            autoComplete="off"
            className="line-field"
            disabled={disabled}
            placeholder={such}
            spellCheck={false}
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
          />
          <Stone disabled={disabled || !text} label={`添加到${name}`} submit tip="添加">
            <AppIcon name="plus" />
          </Stone>
        </form>
      ) : null}
      {items.length ? (
        <ul>
          {items.map((item) => (
            <li className="setting-row" key={item.id}>
              <span className="setting-value is-code is-wide" title={item.id}>
                {item.name}
              </span>
              <button
                aria-label={`移除 ${item.name}`}
                className="icon-button"
                disabled={disabled}
                type="button"
                onClick={() => onRemove(item.id)}
              >
                <AppIcon name="close" size={12} />
              </button>
            </li>
          ))}
        </ul>
      ) : onAdd ? null : (
        <p>无</p>
      )}
    </Tile>
  );
}
