import { httpRouter } from 'convex/server';
import { internal } from './_generated/api';
import { httpAction } from './_generated/server';

const http = httpRouter();

/**
 * GET /stats?from=YYYY-MM-DD with "Authorization: Bearer <STATS_SECRET>".
 * Daily counts for the DevRel workstation, at most the last 62 days.
 */
http.route({
  path: '/stats',
  method: 'GET',
  handler: httpAction(async (ctx, request) => {
    const secret = process.env.STATS_SECRET;
    if (!secret) return json(503, { error: 'Stats are not set up' });
    if (request.headers.get('authorization') !== `Bearer ${secret}`) return json(401, { error: 'Unauthorized' });
    const from = new URL(request.url).searchParams.get('from');
    const earliest = Date.now() - 62 * 24 * 60 * 60 * 1000;
    const asked = from && /^\d{4}-\d{2}-\d{2}$/.test(from) ? Date.parse(`${from}T00:00:00+01:00`) : earliest;
    const rows = await ctx.runQuery(internal.stats.daily, { since: Math.max(asked, earliest) });
    return json(200, { rows });
  }),
});

function json(status: number, data: unknown) {
  return new Response(JSON.stringify(data), { status, headers: { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' } });
}

export default http;
