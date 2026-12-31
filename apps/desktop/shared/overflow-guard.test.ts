import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, test } from 'vitest';

const SRC_ROOT = resolve(__dirname, '../renderer/src');

function ruleBody(relativeCssPath: string, selector: string): string {
  const css = readFileSync(resolve(SRC_ROOT, relativeCssPath), 'utf8');
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const matches = [...css.matchAll(new RegExp(`${escaped}\\s*\\{([^}]*)\\}`, 'g'))];
  expect(matches.length, `expected rule ${selector} in ${relativeCssPath}`).toBeGreaterThan(0);
  return matches.map((m) => m[1] ?? '').join('\n');
}

const NO_HORIZONTAL_SCROLL_RULES: ReadonlyArray<readonly [string, string]> = [
  ['styles/conversation.css', '.activity-stack'],
  ['styles/conversation.css', ".activity-stack[data-display='compact']"],
  ['browser/site-privacy.css', '.browser-site-popover'],
  ['ui/context-menu.css', '.context-menu-items'],
  ['agent-session/dock-card.css', '.dock-card-text'],
  ['agent-session/context-card.css', '.context-card-body'],
  ['agent-team/peer/active-peer-work.css', '.active-peer-work[data-long]'],
  ['agent-session/interruption-review.css', '.interruption-content'],
  ['agent-session/interruption-review.css', '.interruption-output'],
  [
    'agent-session/interruption-review.css',
    ".interruption-review .small-dialog-body > p[role='alert']",
  ],
  ['agent-session/turn-changes.css', '.turn-change-summary'],
  ['agent-session/turn-changes.css', '.turn-change-list'],
  ['agent-team/agent-team.css', '.agent-team-attention'],
  ['agent-team/agent-team.css', '.agent-team-notice p'],
  ['agent-team/agent-team.css', '.agent-team-table'],
  ['agent-team/agent-team.css', '.agent-team-record-changes'],
  ['agent-team/agent-team.css', '.agent-team-record-dock'],
  ['agent-team/graph/agent-graph.css', '.agent-graph-attention'],
  ['agent-team/graph/agent-graph.css', '.agent-graph-groups'],
  ['memory-canvas/memory-cards.css', '.memory-inspector-body'],
  ['memory-canvas/memory-cards.css', '.memory-note-body'],
  ['memory-canvas/memory-page.css', '.memory-list'],
  ['memory-settings/memory-settings.css', '.memory-import-candidates'],
  ['review/review.css', '.review-menu-branches'],
  ['review/review.css', '.review-file-list'],
  ['review/review.css', '.review-cards'],
  ['agent-session/agent-session.css', '.agent-inspector'],
  ['terminal/process-panel.css', '.process-panel'],
  ['files/files.css', '.file-tree-list'],
  ['styles/settings-shell.css', '.settings-content'],
  ['browser/browser-home.css', '.browser-home'],
];

const GUARDED_SINGLE_COLUMN_GRIDS: ReadonlyArray<readonly [string, string]> = [
  ['activity/activity-summary.css', '.activity-section'],
  ['activity/activity-summary.css', '.activity-section .activity-mode'],
  ['activity/activity-summary.css', '.activity-section ol'],
  ['todo/todo-dock.css', '.todo-dock ul'],
  ['browser/site-privacy.css', '.browser-site-popover'],
  ['agent-team/agent-team.css', '.agent-team-attention'],
  ['agent-team/agent-team.css', '.agent-team-record-dock'],
  ['agent-team/graph/agent-graph.css', '.agent-graph-attention'],
  ['agent-team/graph/agent-graph.css', '.agent-graph-groups'],
];

describe('horizontal overflow guardrails', () => {
  test('interactive popovers, cards, dialogs, panels, and pages forbid horizontal scrollbars', () => {
    for (const [file, selector] of NO_HORIZONTAL_SCROLL_RULES) {
      const body = ruleBody(file, selector);
      expect(body, `${file} ${selector} must hide overflow-x`).toMatch(/overflow-x:\s*hidden;/);
      expect(body, `${file} ${selector} must scroll only on y`).toMatch(/overflow-y:\s*auto;/);
      expect(body, `${file} ${selector} must not use bare overflow: auto`).not.toMatch(
        /(?<!-)\boverflow:\s*auto;/,
      );
    }
  });

  test('single-column grids constrain track width and min-width to prevent intrinsic stretching', () => {
    for (const [file, selector] of GUARDED_SINGLE_COLUMN_GRIDS) {
      const body = ruleBody(file, selector);
      expect(body, `${file} ${selector} must set minmax(0, 1fr)`).toMatch(
        /grid-template-columns:\s*minmax\(0,\s*1fr\);/,
      );
      expect(body, `${file} ${selector} must set min-width: 0`).toMatch(/min-width:\s*0;/);
    }
  });
});
