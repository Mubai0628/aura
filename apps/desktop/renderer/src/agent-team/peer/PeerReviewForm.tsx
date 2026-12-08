import { useId, useState } from 'react';

export function PeerReviewForm({
  original,
  busy,
  onRefuse,
  onRelease,
}: {
  original: string;
  busy: boolean;
  onRefuse: () => void;
  onRelease: (text: string | null) => void;
}) {
  const id = useId();
  const [revised, setRevised] = useState(original);
  const invalid = !revised.trim();
  return (
    <form
      className="peer-review-form"
      noValidate
      onSubmit={(event) => {
        event.preventDefault();
        if (!busy && !invalid) onRelease(revised === original ? null : revised);
      }}
    >
      <textarea
        aria-label="接收内容"
        value={revised}
        maxLength={8000}
        aria-required="true"
        aria-invalid={invalid || undefined}
        aria-describedby={invalid ? `${id}-error` : undefined}
        onChange={(event) => setRevised(event.target.value)}
      />
      {invalid ? (
        <p id={`${id}-error`} role="alert">
          请输入接收内容。
        </p>
      ) : null}
      <div>
        <button className="button is-primary" type="submit" disabled={busy || invalid}>
          确认放行
        </button>
        <button className="button is-ghost" type="button" disabled={busy} onClick={onRefuse}>
          拒绝投递
        </button>
      </div>
    </form>
  );
}
