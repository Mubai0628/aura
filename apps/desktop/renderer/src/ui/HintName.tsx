import './hint-name.css';

/**
 * An option's name. While the pointer rests on its words, or the option's switch has the keyboard,
 * the name wipes out sideways and a one-line hint wipes in over the same space.
 */
export function HintName({
  id,
  name,
  hint,
  onPress,
}: {
  /** The hint's id, for the control that it describes. */
  id?: string | undefined;
  name: string;
  hint?: string | undefined;
  /** Pressing the words; a switch changes as it does when pressed itself. */
  onPress?: (() => void) | undefined;
}) {
  return (
    <span className="hint-name" data-hint={hint ? '' : undefined}>
      <span className={onPress ? 'hint-words is-pressable' : 'hint-words'} onClick={onPress}>
        {name}
      </span>
      {hint ? (
        <span className="hint-text" id={id}>
          {hint}
        </span>
      ) : null}
    </span>
  );
}
