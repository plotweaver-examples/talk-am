import { useState } from 'react';
import { PageHead } from '../components/ui';
import { useApp } from '../context';

const list = (value: string) =>
  value
    .split(',')
    .map((w) => w.trim())
    .filter(Boolean);

export function Dictionary() {
  const { view, save } = useApp();
  const { words, soundsLike } = view.settings;
  const [word, setWord] = useState('');
  /** The word whose sounds are being changed, and what is typed for it so far. */
  const [open, setOpen] = useState<{ word: string; sounds: string } | null>(null);

  const add = () => {
    const next = list(word).filter((w) => !words.includes(w));
    if (next.length) void save({ words: [...words, ...next] });
    setWord('');
  };

  const without = (w: string) => Object.fromEntries(Object.entries(soundsLike).filter(([key]) => key !== w));

  const saveSounds = () => {
    if (!open) return;
    const sounds = list(open.sounds);
    const rest = without(open.word);
    void save({ soundsLike: sounds.length ? { ...rest, [open.word]: sounds } : rest });
    setOpen(null);
  };

  return (
    <div className="narrow">
      <PageHead title="Dictionary">
        Names, places, brands and words Talk Am should always spell your way. PlotWeaver listens out for them, and the
        writing keeps your spelling.
      </PageHead>
      <form
        className="add-row"
        onSubmit={(event) => {
          event.preventDefault();
          add();
        }}
      >
        <input value={word} onChange={(e) => setWord(e.target.value)} placeholder="Adaeze, Ọ̀ṣun, Paystack" aria-label="Words to add" />
        <button className="button" disabled={!word.trim()}>
          Add
        </button>
      </form>
      {words.length === 0 ? (
        <p className="empty">No words yet. Add the names you say often, like your colleagues, your street or your shop.</p>
      ) : (
        <>
          <p className="row-detail">Still written wrongly? Click a word and say how it sounds.</p>
          <ul className="chips">
            {words.map((w) => (
              <li key={w} lang="yo" className={open?.word === w ? 'on' : undefined}>
                <button
                  className="chip-word"
                  aria-expanded={open?.word === w}
                  onClick={() => setOpen(open?.word === w ? null : { word: w, sounds: (soundsLike[w] ?? []).join(', ') })}
                >
                  {w}
                  {soundsLike[w] && <span className="chip-sound">sounds like “{soundsLike[w].join('”, “')}”</span>}
                </button>
                <button
                  className="chip-remove"
                  aria-label={`Remove ${w}`}
                  onClick={() => {
                    if (open?.word === w) setOpen(null);
                    void save({ words: words.filter((x) => x !== w), soundsLike: without(w) });
                  }}
                >
                  ×
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
      {open && (
        <form
          className="snippet-form"
          onSubmit={(event) => {
            event.preventDefault();
            saveSounds();
          }}
        >
          <label>
            <span>
              How does <span lang="yo">{open.word}</span> sound?
            </span>
            <input autoFocus lang="yo" value={open.sounds} onChange={(e) => setOpen({ ...open, sounds: e.target.value })} placeholder="olu wa ni shola" />
          </label>
          <p className="row-detail">
            Write what Talk Am types when it gets the word wrong. It will put your spelling there instead, every time.
            Separate more than one with a comma.
          </p>
          <div className="form-actions">
            <button className="button">Save</button>
            <button type="button" className="text-button" onClick={() => setOpen(null)}>
              Cancel
            </button>
          </div>
        </form>
      )}
    </div>
  );
}
