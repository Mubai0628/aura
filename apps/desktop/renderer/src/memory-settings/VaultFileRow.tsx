/** One file of a Vault check or repair: the note's title, else its path, and what was found. */
export function VaultFileRow({
  path,
  title,
  note,
}: {
  path: string;
  title?: string | null | undefined;
  note: string;
}) {
  return (
    <li>
      <span className="memory-change-title" title={title ?? path}>
        {title ?? path}
      </span>
      <small title={note}>
        {title ? (
          <>
            <code>{path}</code>
            {' · '}
          </>
        ) : null}
        {note}
      </small>
    </li>
  );
}
