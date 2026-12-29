import { useState } from 'react';
import { api, errorText, langOf, languageList, type Entry, type Learned } from '../api';
import { LearnOffer } from './learn';
import { togglePlaying, toggleReading, useReading } from '../reading';

const KIND: Record<Entry['kind'], string | null> = {
  dictation: null,
  command: 'Command',
  snippet: 'Snippet',
  voicenote: 'Voice note',
};

function time(at: number): string {
  return new Date(at).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
}

function length(seconds: number): string {
  const whole = Math.max(1, Math.round(seconds));
  return whole < 60 ? `${whole} second${whole === 1 ? '' : 's'}` : `${Math.floor(whole / 60)} min ${whole % 60} s`;
}

const STATE: Record<Exclude<Entry['progress'], 'done'>, string> = {
  waiting: 'Waiting to be written',
  failed: 'Not written yet',
  unfinished: 'Not finished',
  cancelled: 'Cancelled',
};

export function EntryCard(props: { entry: Entry; onDelete?: (id: number) => void }) {
  return props.entry.progress === 'done' ? <Written {...props} /> : <Recorded {...props} />;
}

/** A recording that has no text yet: hear it, write it or delete it. */
function Recorded({ entry, onDelete }: { entry: Entry; onDelete?: (id: number) => void }) {
  const [writing, setWriting] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const { playing } = useReading();
  const playId = `recording-${entry.id}`;

  const retry = async () => {
    setWriting(true);
    setProblem(null);
    try {
      await api.retryEntry(entry.id);
    } catch (e) {
      setProblem(errorText(e));
    }
    setWriting(false);
  };

  return (
    <article className="entry saved">
      <div className="entry-meta">
        <span>{time(entry.at)}</span>
        {entry.app && <span>{`in ${entry.app}`}</span>}
        <span className="tag attention">{STATE[entry.progress as keyof typeof STATE]}</span>
      </div>
      <p className="entry-text">Your recording is saved: {length(entry.seconds)}.</p>
      <p className="entry-problem">
        {problem ?? entry.problem}
        {entry.progress === 'waiting' && ' Talk Am will write it by itself when it can.'}
      </p>
      <div className="entry-foot">
        <button className="button" onClick={() => void retry()} disabled={writing}>
          {writing ? 'Writing…' : entry.progress === 'unfinished' ? 'Finish this one' : 'Retry'}
        </button>
        <span className="entry-actions">
          <button className="text-button" onClick={() => void togglePlaying(playId, entry.id)}>
            {playing === playId ? 'Stop' : 'Play'}
          </button>
          {onDelete && (
            <button className="text-button danger" onClick={() => onDelete(entry.id)}>
              Delete
            </button>
          )}
        </span>
      </div>
    </article>
  );
}

function Written({ entry, onDelete }: { entry: Entry; onDelete?: (id: number) => void }) {
  const [copied, setCopied] = useState(false);
  const [open, setOpen] = useState(false);
  const [fixing, setFixing] = useState<string | null>(null);
  const [learned, setLearned] = useState<Learned[]>([]);
  const [problem, setProblem] = useState<string | null>(null);
  const { playing } = useReading();
  const readId = `entry-${entry.id}`;
  const heard = languageList(entry.languages);

  const saveFix = async () => {
    if (fixing === null) return;
    setProblem(null);
    try {
      setLearned(await api.fixEntry(entry.id, fixing));
      setFixing(null);
    } catch (e) {
      setProblem(errorText(e));
    }
  };

  return (
    <article className="entry">
      <div className="entry-meta">
        <span>{time(entry.at)}</span>
        {entry.app && <span>{entry.kind === 'voicenote' ? entry.app : `in ${entry.app}`}</span>}
        {KIND[entry.kind] && <span className="tag">{KIND[entry.kind]}</span>}
      </div>
      {fixing === null ? (
        <p className="entry-text" lang={langOf(entry.languages)}>
          {entry.text}
        </p>
      ) : (
        <form
          className="entry-fix"
          onSubmit={(event) => {
            event.preventDefault();
            void saveFix();
          }}
        >
          <textarea
            autoFocus
            rows={Math.min(8, fixing.split('\n').length + 1)}
            lang={langOf(entry.languages)}
            aria-label="Fix the text"
            value={fixing}
            onChange={(e) => setFixing(e.target.value)}
          />
          <button className="button" disabled={!fixing.trim()}>
            Save
          </button>
          <button type="button" className="text-button" onClick={() => setFixing(null)}>
            Cancel
          </button>
        </form>
      )}
      {problem && <p className="field-error">{problem}</p>}
      <LearnOffer found={learned} onDone={(word) => setLearned((all) => all.filter((l) => l.word !== word))} />
      <div className="entry-foot">
        <button className="text-button muted" onClick={() => setOpen((o) => !o)} aria-expanded={open}>
          {entry.kind === 'command' ? 'Instruction' : entry.kind === 'voicenote' ? 'What was said' : 'What you said'}
          {heard ? ` · ${heard}` : ''}
        </button>
        <span className="entry-actions">
          <button className="text-button" onClick={() => void toggleReading(readId, entry.text)}>
            {playing === readId ? 'Stop' : 'Listen'}
          </button>
          <button
            className="text-button"
            onClick={() => {
              void api.copy(entry.text).then(() => {
                setCopied(true);
                setTimeout(() => setCopied(false), 1500);
              });
            }}
          >
            {copied ? 'Copied' : 'Copy'}
          </button>
          {entry.id > 0 && fixing === null && (
            <button className="text-button" onClick={() => setFixing(entry.text)}>
              Fix
            </button>
          )}
          {entry.recording !== null && (
            <button className="text-button" onClick={() => void togglePlaying(`recording-${entry.id}`, entry.id)}>
              {playing === `recording-${entry.id}` ? 'Stop' : 'Play recording'}
            </button>
          )}
          {onDelete && (
            <button className="text-button danger" onClick={() => onDelete(entry.id)}>
              Delete
            </button>
          )}
        </span>
      </div>
      {open && (
        <p className="entry-heard" lang={langOf(entry.languages)}>
          {entry.heard}
        </p>
      )}
    </article>
  );
}
