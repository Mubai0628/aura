import { describe, expect, it } from 'vitest';

import { AttentionBadge, BADGE_SIZE, badgePixels, redDotPixels } from './attention-badge.js';

describe('the attention badge on the taskbar button', () => {
  it('tracks notice kinds until looked at or cleared', () => {
    const applied: Array<{ ids: string[]; kinds: string[] }> = [];
    const state: { front?: string } = {};
    const badge = new AttentionBadge({
      apply: (unseen, entries) =>
        applied.push({ ids: [...unseen], kinds: entries.map((e) => e.kind) }),
      inFront: (sessionId) => sessionId === state.front,
    });
    badge.add('ses_a', 'completed');
    badge.add('ses_b', 'question');
    badge.add('ses_a', 'completed');
    badge.add('ses_a', 'approval');
    expect(applied).toEqual([
      { ids: ['ses_a'], kinds: ['completed'] },
      { ids: ['ses_a', 'ses_b'], kinds: ['completed', 'question'] },
      { ids: ['ses_a', 'ses_b'], kinds: ['approval', 'question'] },
    ]);
    expect(badge.unseen).toEqual(['ses_a', 'ses_b']);
    badge.clearMatching((id, kind) => id === 'ses_b' && kind === 'question');
    expect(badge.entries).toEqual([{ sessionId: 'ses_a', kind: 'approval' }]);
    badge.look();
    expect(applied).toHaveLength(4);
    state.front = 'ses_a';
    badge.look();
    expect(applied.at(-1)).toEqual({ ids: [], kinds: [] });
    expect(badge.count).toBe(0);
  });

  it('draws smooth 32x32 anti-aliased BGRA discs for warning, danger, and completed tones', () => {
    const px = (buffer: Buffer, x: number, y: number) => [
      ...buffer.subarray((y * BADGE_SIZE + x) * 4, (y * BADGE_SIZE + x) * 4 + 4),
    ];
    for (const tone of ['warning', 'danger', 'completed'] as const) {
      const pixels = badgePixels(tone);
      expect(pixels.length).toBe(BADGE_SIZE * BADGE_SIZE * 4);
      expect(px(pixels, 0, 0), `${tone} corner is clear`).toEqual([0, 0, 0, 0]);
      const center = px(pixels, 16, 16);
      expect(center[3], `${tone} center is opaque`).toBe(0xff);
      const rim = px(pixels, 26, 16);
      expect(rim[0], `${tone} white rim B`).toBeGreaterThan(240);
      expect(rim[1], `${tone} white rim G`).toBeGreaterThan(240);
      expect(rim[2], `${tone} white rim R`).toBeGreaterThan(240);
    }
    const warning = px(badgePixels('warning'), 16, 16);
    const danger = px(badgePixels('danger'), 16, 16);
    const completed = px(badgePixels('completed'), 16, 16);
    expect(warning[2], 'amber is warm red-shifted').toBeGreaterThan(warning[0]!);
    expect(danger[2], 'danger is red-dominant').toBeGreaterThan(danger[1]!);
    expect(completed[0], 'completed slate-teal is blue-dominant').toBeGreaterThan(completed[2]!);
    expect(redDotPixels().equals(badgePixels('danger'))).toBe(true);
  });
});
