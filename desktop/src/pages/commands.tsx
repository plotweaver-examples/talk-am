import { useState } from 'react';
import { errorText, type SavedCommand } from '../api';
import { ShortcutField } from '../components/shortcut-field';
import { Keycaps, PageHead } from '../components/ui';
import { useApp } from '../context';

const IDEAS: { name: string; instruction: string }[] = [
  { name: 'Make it formal', instruction: 'Rewrite this in polite, formal English for someone I respect. Keep every fact.' },
  { name: 'Make it shorter', instruction: 'Make this shorter. Keep every name, amount, date and request.' },
  { name: 'Fix my English', instruction: 'Fix the grammar and spelling. Change nothing else, and keep any Pidgin or Yorùbá as it is.' },
  { name: 'Turn it to Pidgin', instruction: 'Translate this to Pidgin.' },
];

const EMPTY: SavedCommand = { name: '', instruction: '', shortcut: '' };

export function Commands() {
  const { view, save } = useApp();
  const { commands, commandShortcut, provider } = view.settings;
  const [draft, setDraft] = useState<SavedCommand>(EMPTY);
  /** The name of the one being changed, or null for a new one. */
  const [editing, setEditing] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const ideas = IDEAS.filter((idea) => !commands.some((c) => c.name === idea.name));
  const ready = draft.name.trim() && draft.instruction.trim();

  const store = async (next: SavedCommand[]) => {
    setError(null);
    try {
      await save({ commands: next });
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    }
  };

  const submit = async () => {
    if (!ready) return;
    const command = { ...draft, name: draft.name.trim(), instruction: draft.instruction.trim() };
    const same = (name: string) => name.toLowerCase() === command.name.toLowerCase();
    if (command.name !== editing && commands.some((c) => same(c.name) && c.name !== editing)) {
      setError(`You already have a command called “${command.name}”.`);
      return;
    }
    const next = editing === null ? [...commands, command] : commands.map((c) => (c.name === editing ? command : c));
    if (await store(next)) {
      setDraft(EMPTY);
      setEditing(null);
    }
  };

  return (
    <div className="narrow">
      <PageHead title="Commands">
        Name an instruction once and use it on any text. Select the text, then press the command’s own keys, or hold{' '}
        <Keycaps shortcut={commandShortcut} platform={view.platform} /> and say its name.
      </PageHead>

      {provider === 'none' && (
        <div className="notice">
          <p>Commands need a writing model. Choose one in Settings.</p>
        </div>
      )}

      <form
        className="snippet-form"
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <label>
          <span>Name</span>
          <input value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} placeholder="Make it formal" />
        </label>
        <label>
          <span>What to do with the selected text</span>
          <textarea
            rows={3}
            value={draft.instruction}
            onChange={(e) => setDraft({ ...draft, instruction: e.target.value })}
            placeholder="Rewrite this in polite, formal English. Keep every fact."
          />
        </label>
        <div className="command-keys">
          <span>Keys</span>
          <ShortcutField
            value={draft.shortcut}
            platform={view.platform}
            label="Keys for this command"
            onChange={async (shortcut) => setDraft((d) => ({ ...d, shortcut }))}
          />
          {draft.shortcut && (
            <button type="button" className="text-button" onClick={() => setDraft({ ...draft, shortcut: '' })}>
              Clear
            </button>
          )}
        </div>
        {error && (
          <p className="field-error" role="alert">
            {error}
          </p>
        )}
        <div className="form-actions">
          <button className="button" disabled={!ready}>
            {editing === null ? 'Save command' : 'Save changes'}
          </button>
          {editing !== null && (
            <button
              type="button"
              className="text-button"
              onClick={() => {
                setDraft(EMPTY);
                setEditing(null);
                setError(null);
              }}
            >
              Cancel
            </button>
          )}
        </div>
      </form>

      {ideas.length > 0 && editing === null && (
        <div className="ideas">
          <p className="row-detail">Start from one of these:</p>
          <div className="segmented">
            {ideas.map((idea) => (
              <button key={idea.name} type="button" onClick={() => setDraft({ ...idea, shortcut: '' })}>
                {idea.name}
              </button>
            ))}
          </div>
        </div>
      )}

      {commands.length === 0 ? (
        <p className="empty">No commands yet.</p>
      ) : (
        <ul className="snippets">
          {commands.map((c) => (
            <li key={c.name}>
              <p className="snippet-trigger">{c.name}</p>
              <p className="snippet-text" lang="yo">
                {c.instruction}
              </p>
              <div className="snippet-side">
                {c.shortcut && <Keycaps shortcut={c.shortcut} platform={view.platform} />}
                <button
                  className="text-button"
                  aria-label={`Change ${c.name}`}
                  onClick={() => {
                    setDraft(c);
                    setEditing(c.name);
                    setError(null);
                  }}
                >
                  Change
                </button>
                <button className="text-button danger" aria-label={`Delete ${c.name}`} onClick={() => void store(commands.filter((x) => x.name !== c.name))}>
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
