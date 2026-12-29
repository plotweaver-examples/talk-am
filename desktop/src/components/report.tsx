import { useEffect, useState } from 'react';
import { save as saveDialog } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import { api, errorText, type Entry, type Include } from '../api';
import { useApp } from '../context';
import { Dialog } from './ui';

const RECENT = 8;
const ISSUES = 'https://github.com/plotweaver-examples/talk-am/issues/new';

/** Makes a report file with only the text and sound the person ticks, and shows it first. */
export function ReportDialog({ onClose }: { onClose: () => void }) {
  const { view } = useApp();
  const [entries, setEntries] = useState<Entry[]>([]);
  const [include, setInclude] = useState<Record<number, Include>>({});
  const [what, setWhat] = useState('');
  const [preview, setPreview] = useState('');
  const [saved, setSaved] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    void api.history('').then((all) => setEntries(all.slice(0, RECENT)));
  }, []);

  useEffect(() => {
    void api.previewReport(what, Object.values(include)).then(setPreview);
  }, [what, include]);

  const tick = (id: number, part: 'text' | 'sound', on: boolean) => {
    setSaved(false);
    setInclude((all) => ({ ...all, [id]: { ...(all[id] ?? { id, text: false, sound: false }), [part]: on } }));
  };

  const save = async () => {
    setError(null);
    try {
      const path = await saveDialog({ defaultPath: 'talk-am-report.zip', filters: [{ name: 'Zip', extensions: ['zip'] }] });
      if (!path) return;
      await api.saveReport(path, what, Object.values(include));
      setSaved(true);
    } catch (e) {
      setError(errorText(e));
    }
  };

  const openIssue = () => {
    const body = `${what.trim()}\n\nTalk Am ${view.version} on ${view.platform}`;
    void openUrl(`${ISSUES}?title=${encodeURIComponent('Problem: ')}&body=${encodeURIComponent(body)}`);
  };

  return (
    <Dialog title="Report a problem" onClose={onClose} wide>
      <label className="field">
        <span>What happened?</span>
        <textarea rows={3} value={what} onChange={(e) => setWhat(e.target.value)} placeholder="What you did, what you expected and what you got" />
      </label>

      {entries.length > 0 && (
        <fieldset className="report-entries">
          <legend>Add a dictation, only if you want to. Nothing is added unless you tick it.</legend>
          {entries.map((entry) => {
            const name = entry.text || entry.problem || 'Recording';
            return (
              <div key={entry.id} className="report-entry">
                <span className="report-text">{name}</span>
                <label>
                  <input
                    type="checkbox"
                    checked={include[entry.id]?.text ?? false}
                    onChange={(e) => tick(entry.id, 'text', e.target.checked)}
                    aria-label={`Add the text of: ${name.slice(0, 60)}`}
                  />{' '}
                  Text
                </label>
                <label className={entry.recording === null ? 'off' : undefined}>
                  <input
                    type="checkbox"
                    disabled={entry.recording === null}
                    checked={include[entry.id]?.sound ?? false}
                    onChange={(e) => tick(entry.id, 'sound', e.target.checked)}
                    aria-label={`Add the sound of: ${name.slice(0, 60)}`}
                  />{' '}
                  Sound
                </label>
              </div>
            );
          })}
        </fieldset>
      )}

      <details className="report-preview">
        <summary>See exactly what the report says</summary>
        <pre tabIndex={0}>{preview}</pre>
      </details>

      <p className="row-detail">
        The report is a file on your computer. Talk Am sends it nowhere. GitHub is public, so attach the file there only if
        you are happy for anyone to see it.
      </p>
      {error && <p className="field-error">{error}</p>}
      {saved && (
        <p className="ok" role="status">
          Report saved.
        </p>
      )}
      <div className="dialog-actions">
        <button className="button ghost" onClick={onClose}>
          Close
        </button>
        <button className="button ghost" onClick={openIssue} disabled={!what.trim()}>
          Open GitHub
        </button>
        <button className="button" onClick={() => void save()} disabled={!what.trim()}>
          Save the report
        </button>
      </div>
    </Dialog>
  );
}
