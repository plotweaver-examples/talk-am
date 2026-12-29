import { useEffect, useState } from 'react';
import { disable, enable, isEnabled } from '@tauri-apps/plugin-autostart';
import { openUrl } from '@tauri-apps/plugin-opener';
import { api, errorText, HOLD_KEYS, LANGUAGES, WRITE_IN, type KeepHistory, type Place, type Usage } from '../api';
import { KeyField } from '../components/key-field';
import { ModelSettings } from '../components/model-settings';
import { ShortcutField } from '../components/shortcut-field';
import { MicrophoneSettings } from '../components/microphones';
import { ReportDialog } from '../components/report';
import { Choice, Dialog, Keycaps, PageHead, Row, Toggle } from '../components/ui';
import { useApp } from '../context';

const PLACES: { code: Place; label: string }[] = [
  { code: 'topLeft', label: 'Top left' },
  { code: 'top', label: 'Top' },
  { code: 'topRight', label: 'Top right' },
  { code: 'bottomLeft', label: 'Bottom left' },
  { code: 'bottom', label: 'Bottom' },
  { code: 'bottomRight', label: 'Bottom right' },
];

const KEEP: { code: KeepHistory; label: string }[] = [
  { code: 'always', label: 'Keep it' },
  { code: 'day', label: 'For 24 hours' },
  { code: 'never', label: "Don't keep it" },
];

/** Names in a Nigerian language are read and drawn in that language. */
function withLang<T extends string>(options: { code: T; label: string }[]) {
  return options.map((o) => ({ ...o, lang: o.code === 'spoken' || o.code === 'en' ? undefined : o.code }));
}

/** What PlotWeaver says the key has used this month, and a warning before it goes too far. */
function UsageThisMonth() {
  const { view, save } = useApp();
  const [usage, setUsage] = useState<Usage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const alert = view.settings.monthlyAlert;

  useEffect(() => {
    if (!view.hasPlotweaverKey) return;
    let gone = false;
    api
      .usage()
      .then((u) => !gone && (setUsage(u), setError(null)))
      .catch((e) => !gone && setError(errorText(e)));
    return () => {
      gone = true;
    };
  }, [view.hasPlotweaverKey]);

  if (!view.hasPlotweaverKey) return null;
  return (
    <div className="usage">
      <p className="row-title">This month on your PlotWeaver account</p>
      {usage ? (
        <p>
          <strong>{usage.cost.toLocaleString(undefined, { style: 'currency', currency: usage.currency })}</strong>
          {`, with ${Math.round(usage.audioSeconds / 60).toLocaleString()} minutes of sound and ${Math.round(usage.characters).toLocaleString()} characters translated or read aloud.`}
        </p>
      ) : (
        <p className="row-detail">{error ?? 'Checking…'}</p>
      )}
      <p className="row-detail">
        This counts everything your account uses, not only Talk Am. PlotWeaver does not tell apps how much of your plan is
        left.{' '}
        <button className="text-button" onClick={() => void openUrl('https://plotweaver.app')}>
          See your balance at plotweaver.app
        </button>
      </p>
      <label className="usage-alert">
        <span>Warn me when a month gets close to</span>
        <span aria-hidden>$</span>
        <input
          key={alert}
          type="number"
          min={0}
          step={1}
          placeholder="Off"
          aria-label="Warn me when a month gets close to this many dollars"
          defaultValue={alert || ''}
          onBlur={(e) => {
            const value = Math.max(0, Number(e.target.value) || 0);
            if (value !== alert) void save({ monthlyAlert: value });
          }}
        />
      </label>
    </div>
  );
}

/** What stays on this computer, and where Talk Am stays quiet. */
function Privacy() {
  const { view, save } = useApp();
  const { keepHistory, blockedApps, keepRecordings } = view.settings;
  const [asking, setAsking] = useState<KeepHistory | null>(null);
  const [app, setApp] = useState('');

  const choose = async (value: KeepHistory) => {
    // Anything older than a day goes as soon as this is on, so it is said first.
    const old = (await api.history('')).some((e) => e.progress === 'done' && Date.now() - e.at > 86_400_000);
    if (value !== 'always' && old) setAsking(value);
    else void save({ keepHistory: value });
  };

  return (
    <section className="group">
      <h2>Privacy</h2>
      <p className="row-title">Your history</p>
      <Choice label="Your history" value={keepHistory} options={KEEP} onChange={(value) => void choose(value)} />
      <p className="row-detail">
        {
          {
            always: 'Texts stay on this computer until you delete them.',
            day: 'Texts are deleted after 24 hours.',
            never: 'Texts are typed and then forgotten. One that could not be typed or written yet is kept for a day, so you never lose it.',
          }[keepHistory]
        }
      </p>
      <Row
        title="Keep recordings"
        detail="Keeps each recording on this computer for 14 days, so you can play it back in History. Off, a recording is deleted as soon as its text is written."
      >
        <Toggle
          checked={keepRecordings && keepHistory !== 'never'}
          onChange={(value) => void save({ keepRecordings: value, ...(value && keepHistory === 'never' ? { keepHistory: 'day' } : {}) })}
          label="Keep recordings"
        />
      </Row>
      <p className="row-title">Turn Talk Am off in these apps</p>
      <p className="row-detail">
        It won’t listen, read or type there. A name also covers websites, so “GTBank” covers the bank’s app and its site.
      </p>
      <form
        className="add-row"
        onSubmit={(event) => {
          event.preventDefault();
          const name = app.trim();
          if (!name) return;
          if (!blockedApps.some((a) => a.toLowerCase() === name.toLowerCase())) void save({ blockedApps: [...blockedApps, name] });
          setApp('');
        }}
      >
        <input value={app} onChange={(e) => setApp(e.target.value)} placeholder="App or website, like GTBank" aria-label="App or website to turn Talk Am off in" />
        <button className="button" disabled={!app.trim()}>
          Add
        </button>
      </form>
      {blockedApps.length > 0 && (
        <ul className="app-styles">
          {blockedApps.map((name) => (
            <li key={name}>
              <span>{name}</span>
              <button className="text-button danger" aria-label={`Remove ${name}`} onClick={() => void save({ blockedApps: blockedApps.filter((a) => a !== name) })}>
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
      {asking && (
        <Dialog title="Delete your older texts?" onClose={() => setAsking(null)}>
          <p>
            Texts older than 24 hours will be deleted from this computer now, with any recordings kept with them. This can’t
            be undone. Your word count stays.
          </p>
          <div className="dialog-actions">
            <button className="button ghost" onClick={() => setAsking(null)}>
              Keep my history
            </button>
            <button
              className="button danger"
              onClick={() => {
                void save({ keepHistory: asking });
                setAsking(null);
              }}
            >
              Delete them
            </button>
          </div>
        </Dialog>
      )}
    </section>
  );
}

export function SettingsPage() {
  const { view, save, setKey } = useApp();
  const { settings, platform } = view;
  const [atLogin, setAtLogin] = useState(false);
  const [reporting, setReporting] = useState(false);
  const [shortcutError, setShortcutError] = useState<string | null>(null);

  useEffect(() => {
    isEnabled()
      .then(setAtLogin)
      .catch(() => undefined);
  }, []);

  const shortcut = (field: 'dictateShortcut' | 'commandShortcut' | 'readShortcut' | 'pasteShortcut' | 'swapShortcut') => async (value: string) => {
    setShortcutError(null);
    try {
      await save({ [field]: value });
    } catch (e) {
      setShortcutError(errorText(e));
    }
  };

  return (
    <div className="narrow settings">
      <PageHead title="Settings">
        Your keys stay in your {platform === 'macos' ? 'Keychain' : 'Credential Manager'}. Talk Am sends your voice
        straight to the services you pick, nowhere else.
      </PageHead>

      <section className="group">
        <h2>PlotWeaver</h2>
        <p className="row-detail">
          Hears English, Pidgin, Yorùbá, Hausa and Igbo, even mixed in one sentence, and translates between them.{' '}
          <button className="text-button" onClick={() => void openUrl('https://plotweaver.app')}>
            Get a key at plotweaver.app
          </button>
        </p>
        <KeyField
          saved={view.hasPlotweaverKey}
          placeholder="Paste your PlotWeaver key"
          onSave={(value) => setKey('plotweaver', value)}
        />
        <UsageThisMonth />
      </section>

      <section className="group">
        <h2>Writing model</h2>
        <p className="row-detail">
          Turns what you said into clean text and runs command mode. Bring a key from any of these.
        </p>
        <ModelSettings />
      </section>

      <section className="group">
        <h2>Write it in</h2>
        <Choice label="Write it in" value={settings.writeIn} options={withLang(WRITE_IN)} onChange={(writeIn) => void save({ writeIn })} />
        <p className="row-detail">You can also switch this from the menu bar icon, or on the pill while you talk.</p>
      </section>

      <section className="group">
        <h2>Read aloud in</h2>
        <Choice label="Read aloud in" value={settings.readIn} options={withLang(LANGUAGES)} onChange={(readIn) => void save({ readIn })} />
        <p className="row-detail">
          PlotWeaver translates the selected text into this language first when it is written in another one, then reads
          it in a native voice.
        </p>
      </section>

      <section className="group">
        <h2>Shortcuts</h2>
        {platform !== 'linux' && (
          <div className="hold-key">
            <p className="row-title">Hold one key to talk</p>
            <p className="row-detail">
              Hold it and talk, or tap it once for hands-free. Pressed with another key, it is left alone, so your key
              combinations still work.
            </p>
            <Choice
              label="Hold one key to talk"
              value={settings.holdKey}
              options={HOLD_KEYS[platform]}
              onChange={(holdKey) => void save({ holdKey })}
            />
            {view.globeKeyBusy && (
              <p className="row-detail">
                Fn also opens the emoji picker or switches your input source right now.{' '}
                <button className="text-button" onClick={() => void api.askPermission('keyboard')}>
                  Open Keyboard settings
                </button>{' '}
                and set “Press 🌐 key to” to Do Nothing.
              </p>
            )}
          </div>
        )}
        <Row title="Talk" detail="Hold to talk, or tap once for hands-free. Works alongside the key above.">
          <ShortcutField label="Talk" value={settings.dictateShortcut} platform={platform} onChange={shortcut('dictateShortcut')} />
        </Row>
        <Row title="Command" detail="Select text, hold and say what to do with it.">
          <ShortcutField label="Command" value={settings.commandShortcut} platform={platform} onChange={shortcut('commandShortcut')} />
        </Row>
        <Row title="Read aloud" detail="Select text and press it once to hear it. Press again to stop.">
          <ShortcutField label="Read aloud" value={settings.readShortcut} platform={platform} onChange={shortcut('readShortcut')} />
        </Row>
        <Row title="Paste last again" detail="Pastes your last text wherever the cursor is.">
          <ShortcutField label="Paste last again" value={settings.pasteShortcut} platform={platform} onChange={shortcut('pasteShortcut')} />
        </Row>
        <Row title="Exact words" detail="Swaps the text just typed for the exact words you said, and back.">
          <ShortcutField label="Exact words" value={settings.swapShortcut} platform={platform} onChange={shortcut('swapShortcut')} />
        </Row>
        <Row title="Cancel" detail="Stops listening or writing, and types nothing.">
          <Keycaps shortcut="Esc" platform={platform} />
        </Row>
        {shortcutError && <p className="field-error" role="alert">{shortcutError}</p>}
      </section>

      <MicrophoneSettings />

      <Privacy />

      <section className="group">
        <h2>General</h2>
        <Row
          title="Data saver"
          detail="Sends your voice compressed: about 0.2 MB for each minute you talk, down from about 1.9 MB. Live words are off while this is on."
        >
          <Toggle checked={settings.dataSaver} onChange={(value) => void save({ dataSaver: value })} label="Data saver" />
        </Row>
        <Row title="Live words" detail="Show your words above the pill while you talk.">
          <Toggle
            checked={settings.liveWords && !settings.dataSaver}
            onChange={(value) => void save({ liveWords: value, ...(value ? { dataSaver: false } : {}) })}
            label="Live words"
          />
        </Row>
        <Row title="Sounds" detail="A soft click when listening starts and stops.">
          <Toggle checked={settings.sounds} onChange={(value) => void save({ sounds: value })} label="Sounds" />
        </Row>
        <div className="stack">
          <p className="row-title">Where the pill shows</p>
          <Choice label="Where the pill shows" value={settings.pill} options={PLACES} onChange={(pill) => void save({ pill })} />
          <p className="row-detail">You can also drag the pill there while it is showing.</p>
        </div>
        {view.updatesItself && (
          <Row
            title="Update by itself"
            detail={
              platform === 'macos'
                ? 'Installs new versions when you are not talking. Your Mac will ask you to allow Talk Am to type again after each one.'
                : 'Installs new versions when you are not talking.'
            }
          >
            <Toggle checked={settings.autoUpdate} onChange={(value) => void save({ autoUpdate: value })} label="Update by itself" />
          </Row>
        )}
        <Row title="Open at login" detail="Start Talk Am when you sign in.">
          <Toggle
            checked={atLogin}
            label="Open at login"
            onChange={(value) => {
              void (value ? enable() : disable()).then(() => setAtLogin(value));
            }}
          />
        </Row>
        {platform === 'macos' && (
          <Row
            title="Typing for you"
            detail={view.canType ? 'Allowed.' : 'Needed to paste text and read your selection.'}
          >
            {view.canType ? (
              <span className="ok">Allowed</span>
            ) : (
              <button className="button" onClick={() => void api.askPermission('typing')}>
                Allow
              </button>
            )}
          </Row>
        )}
      </section>

      <p className="about">
        Talk Am {view.version}. Free and open source.{' '}
        <button className="text-button" onClick={() => void openUrl('https://github.com/plotweaver-examples/talk-am')}>
          Source on GitHub
        </button>
        {' · '}
        <button className="text-button" onClick={() => setReporting(true)}>
          Report a problem
        </button>
      </p>
      {reporting && <ReportDialog onClose={() => setReporting(false)} />}
    </div>
  );
}
