import { describe, expect, it } from 'vitest';
import { countRows, lagosDay } from '../convex/stats';

describe('stats', () => {
  it('counts per Lagos day, metric and source', () => {
    const at = Date.parse('2026-12-24T23:30:00Z'); // 00:30 on the 25th in Lagos
    expect(lagosDay(at)).toBe('2026-12-25');
    const rows = countRows(
      [{ at, utmSource: 'X' }, { at }, { at, utmSource: 'x' }],
      [{ at, source: 'devto' }],
      [{ startedAt: at }],
    );
    expect(rows).toEqual([
      { day: '2026-12-25', metric: 'demo_uses', source: 'devto', value: 1 },
      { day: '2026-12-25', metric: 'downloads', source: 'direct', value: 1 },
      { day: '2026-12-25', metric: 'downloads', source: 'x', value: 2 },
      { day: '2026-12-25', metric: 'visits', source: 'direct', value: 1 },
    ]);
  });
});
