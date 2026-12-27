import { useCallback, useEffect, useState } from 'react';
import { api } from '../api';
import { useApp } from '../context';

/** Which microphone to use, in order. The first one that is connected is used. */
export function MicrophoneSettings() {
  const { view, save } = useApp();
  const chosen = view.settings.microphones;
  const [connected, setConnected] = useState<string[]>([]);

  const load = useCallback(() => void api.microphones().then(setConnected), []);

  // Looks again whenever the window comes forward, as after plugging in a headset.
  useEffect(() => {
    load();
    window.addEventListener('focus', load);
    return () => window.removeEventListener('focus', load);
  }, [load]);

  const others = connected.filter((name) => !chosen.includes(name));
  const using = chosen.find((name) => connected.includes(name)) ?? connected[0];
  const choose = (microphones: string[]) => void save({ microphones });
  const moveUp = (name: string) => {
    const at = chosen.indexOf(name);
    const rest = chosen.filter((n) => n !== name);
    choose([...rest.slice(0, at - 1), name, ...rest.slice(at - 1)]);
  };

  return (
    <section className="group">
      <h2>Microphone</h2>
      <p className="row-detail">
        Talk Am uses the first one on this list that is connected. If you unplug it while talking, the next one takes
        over. With no list, it uses your computer’s own choice.
      </p>
      <ol className="mics">
        {chosen.map((name, i) => (
          <li key={name}>
            <span className="mic-name">{name}</span>
            {name === using ? <span className="ok">In use</span> : !connected.includes(name) && <span>Not connected</span>}
            {i > 0 && (
              <button
                className="text-button"
                aria-label={`Move ${name} up`}
                onClick={() => moveUp(name)}
              >
                Move up
              </button>
            )}
            <button
              className="text-button danger"
              aria-label={`Remove ${name}`}
              onClick={() => choose(chosen.filter((n) => n !== name))}
            >
              Remove
            </button>
          </li>
        ))}
        {others.map((name) => (
          <li key={name} className="other">
            <span className="mic-name">{name}</span>
            {name === using && <span className="ok">In use</span>}
            <button className="text-button" aria-label={`Add ${name} to the list`} onClick={() => choose([...chosen, name])}>
              Add to list
            </button>
          </li>
        ))}
      </ol>
      {connected.length === 0 && (
        <p className="row-detail">
          No microphone found. Plug one in, or{' '}
          <button className="text-button" onClick={() => void api.askPermission('microphone')}>
            check that Talk Am is allowed to use it
          </button>
          .
        </p>
      )}
    </section>
  );
}
