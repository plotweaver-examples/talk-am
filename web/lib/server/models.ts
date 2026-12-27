import { createAnthropic } from '@ai-sdk/anthropic';
import { required } from './env';
import { createPlotweaverClient, type PlotWeaver } from './plotweaver';
import { createWriter, type Writer } from './writer';

/** Haiku is quick, and people wait on every dictation. */
const MODEL = 'claude-haiku-5-5';

export function writer(): Writer {
  return createWriter(createAnthropic({ apiKey: required('ANTHROPIC_API_KEY') })(MODEL));
}

export function plotweaver(): PlotWeaver {
  return createPlotweaverClient(required('PLOTWEAVER_API_KEY'));
}
