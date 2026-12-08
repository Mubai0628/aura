import { Fact } from './ApprovalFact';
import type { ChromeFacts } from './chrome-approval-facts';

/** A call in the user's own Chrome: the tab and the site. */
export function ChromeApprovalFacts({ facts, turn }: { facts: ChromeFacts; turn: boolean }) {
  return (
    <>
      <Fact name="标签页">{facts.tab === 'new' ? '新标签页' : facts.tab}</Fact>
      {facts.origin ? (
        <Fact name="网站">
          <code>{facts.origin}</code>
          {facts.confirmed ? null : '（尚未确认）'}
        </Fact>
      ) : null}
      {turn ? <Fact name="本轮允许">只含这个共享里的读取和操作，敏感操作仍会每次询问</Fact> : null}
    </>
  );
}
