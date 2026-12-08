import type { ExecutionApprovalView } from '@aura/contracts/generated';
import { Fact } from './ApprovalFact';

const TOOLS = ['browser.network', 'browser.inspect', 'browser.performance', 'browser.evaluate'];

/** The page a tool of the built-in browser reads or runs a script in. */
export function BrowserApprovalFacts({ view }: { view: ExecutionApprovalView }) {
  const { action, action_kind: tool, resources } = view.operation.content;
  if (!TOOLS.includes(tool)) return null;
  const page = resources.find((resource) => resource.scope_kind === 'browser_page');
  const site = resources.find((resource) => resource.scope_kind === 'browser_site');
  const binding = (action as { binding?: { origin?: string } }).binding;
  return (
    <>
      <Fact name="网站">{binding?.origin ?? site?.host ?? '本地页面'}</Fact>
      <Fact name="页面">
        {page?.page_ref.endsWith('/model')
          ? '内置浏览器的模型页面'
          : page?.page_ref.split('/').at(-1)}
      </Fact>
    </>
  );
}
