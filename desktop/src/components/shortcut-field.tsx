import { useEffect, useState } from 'react';
import { keycaps, shortcutFrom } from '../keys';
import { Keycaps } from './ui';

export function ShortcutField({
  value,
  platform,
  label,
  onChange,
}: {
  value: string;
  platform: string;
  label: string;
  onChange: (shortcut: string) => Promise<void>;
}) {
  const [recording, setRecording] = useState(false);

  useEffect(() => {
    if (!recording) return;
    const down = (event: KeyboardEvent) => {
      event.preventDefault();
      if (event.key === 'Escape') {
        setRecording(false);
        return;
      }
      const shortcut = shortcutFrom(event);
      if (shortcut) {
        setRecording(false);
        void onChange(shortcut);
      }
    };
    window.addEventListener('keydown', down, true);
    return () => window.removeEventListener('keydown', down, true);
  }, [recording, onChange]);

  return (
    <button
      type="button"
      className={recording ? 'shortcut recording' : 'shortcut'}
      aria-label={`${label}: ${value ? keycaps(value, platform).join(' ') : 'none'}. Press to change.`}
      onClick={() => setRecording(true)}
      onBlur={() => setRecording(false)}
    >
      {recording ? (
        <span role="status">Press the new shortcut…</span>
      ) : value ? (
        <Keycaps shortcut={value} platform={platform} />
      ) : (
        <span>Choose keys</span>
      )}
    </button>
  );
}
