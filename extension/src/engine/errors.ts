/** Every message is written to be shown to the person as it is. */
export class TalkError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'TalkError';
  }
}

export const NOTHING_HEARD = 'Nothing heard. Hold the shortcut and talk.';
export const NO_PLOTWEAVER_KEY = 'Add your PlotWeaver key in Talk Am settings.';

/** PlotWeaver names some failures with a code, such as a finished trial. */
function codeOf(body: string): string | undefined {
  try {
    return (JSON.parse(body) as { detail?: { code?: string } }).detail?.code;
  } catch {
    return undefined;
  }
}

export function statusMessage(status: number, body: string): string {
  const code = codeOf(body);
  if (code === 'billing_setup_required') return 'your trial or balance has finished. Add credit in your PlotWeaver account.';
  if (code === 'payment_overdue') return 'a payment is overdue. Settle it in your PlotWeaver account.';
  if (code === 'usage_limit_reached') return 'you have used all your minutes for now. Raise the limit in your PlotWeaver account.';
  if (code === 'access_expired') return 'your access has expired. Renew it in your PlotWeaver account.';
  if (code === 'account_suspended') return 'this account is suspended. Contact PlotWeaver support.';
  if (status === 401 || status === 403) return 'your key was not accepted. Check it in Talk Am settings.';
  if (status === 429) return 'too many requests right now. Try again in a moment.';
  try {
    const value = JSON.parse(body) as Record<string, unknown>;
    const error = value.error;
    const detail =
      (typeof error === 'object' && error && typeof (error as { message?: unknown }).message === 'string'
        ? (error as { message: string }).message
        : undefined) ??
      (typeof error === 'string' ? error : undefined) ??
      (typeof value.message === 'string' ? value.message : undefined) ??
      (typeof value.detail === 'string' ? value.detail : undefined);
    if (detail) return detail;
  } catch {
    // Not JSON; fall through to the status.
  }
  return `request failed (${status})`;
}

export function messageOf(error: unknown): string {
  if (error instanceof TalkError) return error.message;
  return 'Something went wrong. Try again.';
}
