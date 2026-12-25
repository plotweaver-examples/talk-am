import { v } from 'convex/values';
import { internalQuery } from './_generated/server';

/*
 * Daily counts for the PlotWeaver DevRel workstation: app downloads, web demo
 * tries and site visits, each by the utm_source the visit came with. Counts
 * only: no visitor, place, or anything said in the demo leaves this function.
 */

export type StatRow = { day: string; metric: string; source: string; value: number };

/** The day in Lagos (UTC+1, no daylight saving) for a time in milliseconds. */
export function lagosDay(ms: number): string {
  return new Date(ms + 60 * 60 * 1000).toISOString().slice(0, 10);
}

const cleanSource = (source: string | undefined) => (source ? source.toLowerCase().slice(0, 60) : 'direct');

export function countRows(
  downloads: { at: number; utmSource?: string }[],
  demoUses: { at: number; source?: string }[],
  sessions: { startedAt: number; utmSource?: string }[],
): StatRow[] {
  const counts = new Map<string, number>();
  const bump = (day: string, metric: string, source: string) => {
    const key = `${day}|${metric}|${source}`;
    counts.set(key, (counts.get(key) ?? 0) + 1);
  };
  for (const d of downloads) bump(lagosDay(d.at), 'downloads', cleanSource(d.utmSource));
  for (const u of demoUses) bump(lagosDay(u.at), 'demo_uses', cleanSource(u.source));
  for (const s of sessions) bump(lagosDay(s.startedAt), 'visits', cleanSource(s.utmSource));
  return [...counts.entries()]
    .map(([key, value]) => {
      const [day, metric, source] = key.split('|');
      return { day: day!, metric: metric!, source: source!, value };
    })
    .sort((a, b) => a.day.localeCompare(b.day) || a.metric.localeCompare(b.metric) || a.source.localeCompare(b.source));
}

export const daily = internalQuery({
  args: { since: v.number() },
  handler: async (ctx, { since }) => {
    const downloads = await ctx.db.query('downloads').withIndex('by_at', (q) => q.gte('at', since)).collect();
    const sessions = await ctx.db.query('sessions').withIndex('by_startedAt', (q) => q.gte('startedAt', since)).collect();
    const sourceOf = new Map(sessions.map((s) => [s.sessionId, s.utmSource]));
    const uses = await ctx.db.query('demoUses').withIndex('by_at', (q) => q.gte('at', since)).collect();
    return countRows(
      downloads,
      uses.map((u) => ({ at: u.at, source: u.sessionId ? sourceOf.get(u.sessionId) : undefined })),
      sessions,
    );
  },
});
