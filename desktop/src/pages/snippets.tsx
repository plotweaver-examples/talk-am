import { useRef, useState } from 'react';
import type { Snippet } from '../api';
import { PageHead, Toggle } from '../components/ui';
import { useApp } from '../context';

const EMPTY: Snippet = { trigger: '', text: '', rich: false };

/** Shows the marks as they will look: bold, links and lists. */
function Preview({ text }: { text: string }) {
  const spans = (line: string) =>
    line.split(/(\*\*[^*]+\*\*|\[[^\]]+\]\((?:https?:\/\/|mailto:|tel:)[^\s)]+\))/).map((part, i) => {
      if (/^\*\*[^*]+\*\*$/.test(part)) return <strong key={i}>{part.slice(2, -2)}</strong>;
      const link = /^\[([^\]]+)\]\(/.exec(part);
      return link ? <u key={i}>{link[1]}</u> : part;
    });
  return (
    <div className="snippet-text" lang="yo">
      {text.split('\n').map((line, i) => (
        <div key={i} className={line.startsWith('- ') ? 'item' : undefined}>
          {spans(line.replace(/^- /, '')) || ' '}
        </div>
      ))}
    </div>
  );
}

export function Snippets() {
  const { view, save } = useApp();
  const [draft, setDraft] = useState<Snippet>(EMPTY);
  const [editing, setEditing] = useState<string | null>(null);
  const area = useRef<HTMLTextAreaElement>(null);
  const snippets = view.settings.snippets;
  const ready = draft.trigger.trim() && draft.text.trim();

  /** Puts marks round what is selected, or a sample to type over. */
  const mark = (make: (selected: string) => string) => {
    const box = area.current;
    if (!box) return;
    const [from, to] = [box.selectionStart, box.selectionEnd];
    const piece = make(draft.text.slice(from, to));
    setDraft({ ...draft, text: draft.text.slice(0, from) + piece + draft.text.slice(to) });
    requestAnimationFrame(() => {
      box.focus();
      box.setSelectionRange(from, from + piece.length);
    });
  };

  return (
    <div className="narrow">
      <PageHead title="Snippets">
        Say a short phrase on its own and Talk Am types the saved text instead. Good for account details, addresses and
        replies you send every day.
      </PageHead>
      <form
        className="snippet-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (!ready) return;
          const snippet = { ...draft, trigger: draft.trigger.trim() };
          const others = snippets.filter((s) => s.trigger !== snippet.trigger && s.trigger !== editing);
          void save({ snippets: [...others, snippet] });
          setDraft(EMPTY);
          setEditing(null);
        }}
      >
        <label>
          <span>When I say</span>
          <input value={draft.trigger} onChange={(e) => setDraft({ ...draft, trigger: e.target.value })} placeholder="my account details" />
        </label>
        <label>
          <span>Type this</span>
          <textarea ref={area} rows={4} value={draft.text} onChange={(e) => setDraft({ ...draft, text: e.target.value })} placeholder="The text to type" />
        </label>
        <div className="snippet-rich">
          <Toggle checked={draft.rich} onChange={(rich) => setDraft({ ...draft, rich })} label="Use bold, links and lists" />
          <p>
            <strong>Bold, links and lists</strong>
            <br />
            <span className="row-detail">
              {draft.rich
                ? 'Shows in apps that keep formatting, like Gmail and Word. Other apps get plain text.'
                : 'Off, every character is typed exactly as you write it here. Best for account numbers and addresses.'}
            </span>
          </p>
        </div>
        {draft.rich && (
          <>
            <div className="marks" role="group" aria-label="Formatting">
              <button type="button" className="button ghost" onClick={() => mark((t) => `**${t || 'bold words'}**`)}>
                Bold
              </button>
              <button type="button" className="button ghost" onClick={() => mark((t) => `[${t || 'link words'}](https://)`)}>
                Link
              </button>
              <button
                type="button"
                className="button ghost"
                onClick={() =>
                  mark((t) =>
                    (t || 'first point\nsecond point')
                      .split('\n')
                      .map((line) => (line.startsWith('- ') ? line : `- ${line}`))
                      .join('\n'),
                  )
                }
              >
                List
              </button>
            </div>
            {draft.text && <Preview text={draft.text} />}
          </>
        )}
        <div className="form-actions">
          <button className="button" disabled={!ready}>
            {editing === null ? 'Save snippet' : 'Save changes'}
          </button>
          {editing !== null && (
            <button
              type="button"
              className="text-button"
              onClick={() => {
                setDraft(EMPTY);
                setEditing(null);
              }}
            >
              Cancel
            </button>
          )}
        </div>
      </form>
      {snippets.length === 0 ? (
        <p className="empty">No snippets yet.</p>
      ) : (
        <ul className="snippets">
          {snippets.map((s) => (
            <li key={s.trigger}>
              <p className="snippet-trigger">“{s.trigger}”</p>
              {s.rich ? (
                <Preview text={s.text} />
              ) : (
                <p className="snippet-text" lang="yo">
                  {s.text}
                </p>
              )}
              <div className="snippet-side">
                <button
                  className="text-button"
                  aria-label={`Change ${s.trigger}`}
                  onClick={() => {
                    setDraft(s);
                    setEditing(s.trigger);
                  }}
                >
                  Change
                </button>
                <button
                  className="text-button danger"
                  aria-label={`Delete ${s.trigger}`}
                  onClick={() => void save({ snippets: snippets.filter((x) => x.trigger !== s.trigger) })}
                >
                  Delete
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
