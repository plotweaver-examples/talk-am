import '@fontsource/outfit/500.css';
import '@fontsource/outfit/600.css';
import '@fontsource/inter/500.css';
import './overlay.css';
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { listen } from '@tauri-apps/api/event';
import { api, WRITE_IN, type Place, type Status, type WriteIn } from './api';

const BARS = 18;
/** A press that moves less than this is a click, not a drag. */
const DRAG_FROM = 6;

function click(context: AudioContext, rising: boolean) {
  const osc = context.createOscillator();
  const gain = context.createGain();
  const now = context.currentTime;
  osc.frequency.setValueAtTime(rising ? 660 : 880, now);
  osc.frequency.exponentialRampToValueAtTime(rising ? 990 : 520, now + 0.08);
  gain.gain.setValueAtTime(0.0001, now);
  gain.gain.exponentialRampToValueAtTime(0.08, now + 0.01);
  gain.gain.exponentialRampToValueAtTime(0.0001, now + 0.12);
  osc.connect(gain).connect(context.destination);
  osc.start(now);
  osc.stop(now + 0.13);
}

function Overlay() {
  const [status, setStatus] = useState<Status | null>(null);
  const [levels, setLevels] = useState<number[]>(() => Array(BARS).fill(0));
  const [live, setLive] = useState('');
  const [warning, setWarning] = useState<string | null>(null);
  const [language, setLanguage] = useState<WriteIn | null>(null);
  const [choosing, setChoosing] = useState(false);
  const [place, setPlace] = useState<Place>('bottom');
  const sounds = useRef(true);
  const areas = useRef('');
  const audio = useRef<AudioContext | null>(null);
  const previous = useRef<Status['state']>('idle');

  useEffect(() => {
    const loadSettings = () =>
      api
        .view()
        .then((v) => {
          sounds.current = v.settings.sounds;
          setPlace(v.settings.pill);
        })
        .catch(() => undefined);
    void loadSettings();
    const stops = [
      listen<Status>('status', ({ payload }) => {
        if (sounds.current && payload.state !== previous.current) {
          audio.current ??= new AudioContext();
          if (payload.state === 'listening' && previous.current !== 'listening') click(audio.current, true);
          if (payload.state === 'writing') click(audio.current, false);
        }
        if (payload.state === 'listening' && previous.current !== 'listening') {
          setLevels(Array(BARS).fill(0));
          setLive('');
        }
        if (payload.state === 'idle') setLive('');
        if (payload.state !== 'listening') setChoosing(false);
        previous.current = payload.state;
        setStatus(payload);
      }),
      listen<number>('level', ({ payload }) => setLevels((current) => [...current.slice(1), payload])),
      listen<string>('live', ({ payload }) => setLive(payload)),
      listen<string | null>('warning', ({ payload }) => setWarning(payload)),
      listen<WriteIn | null>('language', ({ payload }) => setLanguage(payload)),
      listen<Place>('place', ({ payload }) => setPlace(payload)),
      listen('settings', () => void loadSettings()),
    ];
    return () => stops.forEach((stop) => void stop.then((s) => s()));
  }, []);

  // Tells the app which parts are drawn, so clicks anywhere else reach the app underneath.
  useLayoutEffect(() => {
    const found = [...document.querySelectorAll('[data-hit]')].map((element) => {
      const { x, y, width, height } = element.getBoundingClientRect();
      return { x, y, width, height };
    });
    const now = JSON.stringify(found);
    if (now === areas.current) return;
    areas.current = now;
    void api.pillAreas(found);
  });

  if (!status || status.state === 'idle') return null;

  // Followed on the whole window, because a quick flick leaves the pill before it has moved.
  const down = (event: React.PointerEvent) => {
    if (event.button !== 0) return;
    const [x, y] = [event.screenX, event.screenY];
    let dragging = false;
    const move = (now: PointerEvent) => {
      if (dragging || Math.hypot(now.screenX - x, now.screenY - y) < DRAG_FROM) return;
      dragging = true;
      setChoosing(false);
      void api.dragPill();
    };
    const up = () => {
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
      if (dragging) void api.dropPill();
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
  };
  const pick = (code: WriteIn) => {
    setLanguage(code);
    setChoosing(false);
    void api.writeIn(code);
  };
  const [edge, across] = [place.startsWith('top') ? 'top' : 'bottom', /Left$/.test(place) ? 'left' : /Right$/.test(place) ? 'right' : 'middle'];

  const command = status.mode === 'command';
  const showLive = live && (status.state === 'listening' || status.state === 'writing');

  return (
    <div className={`stage ${edge} ${across}`}>
      {warning && status.state === 'listening' && (
        <p className="warning" role="alert">
          {warning}
        </p>
      )}
      {choosing && language && (
        <div className="languages" data-hit role="group" aria-label="Write it in">
          {WRITE_IN.map((option) => (
            <button
              key={option.code}
              aria-pressed={option.code === language}
              lang={option.code === 'spoken' || option.code === 'en' ? undefined : option.code}
              onClick={() => pick(option.code)}
            >
              {option.label}
            </button>
          ))}
        </div>
      )}
      {showLive && !choosing && (
        <p className="live" lang="yo">
          {live}
        </p>
      )}
      <div
        className={`pill ${status.state}`}
        data-hit
        role="status"
        onPointerDown={down}
      >
        {status.state === 'listening' && (
          <>
            <span className="dot" aria-hidden />
            <span className="bars" aria-hidden>
              {levels.map((level, i) => (
                <i key={i} style={{ height: `${Math.max(3, level * 30)}px` }} />
              ))}
            </span>
            <span className="label">{status.handsFree ? 'Tap again to stop' : command ? 'Command' : 'Listening'}</span>
            {language && (
              <button className="chip" aria-expanded={choosing} onClick={() => setChoosing((open) => !open)}>
                <span lang={language === 'spoken' || language === 'en' ? undefined : language}>
                  {WRITE_IN.find((w) => w.code === language)?.label}
                </span>
              </button>
            )}
          </>
        )}
        {status.state === 'writing' && (
          <>
            <span className="spinner" aria-hidden />
            <span className="label">{command ? (status.message ?? 'Working on it') : 'Writing'}</span>
            <kbd>Esc</kbd>
          </>
        )}
        {status.state === 'reading' && (
          <>
            <span className="speaker" aria-hidden>
              <i />
              <i />
              <i />
            </span>
            <span className="label">Reading in {status.message}</span>
          </>
        )}
        {(status.state === 'error' || status.state === 'notice') && (
          <span className="message" role="alert">
            {status.message}
          </span>
        )}
      </div>
    </div>
  );
}

createRoot(document.getElementById('root')!).render(<Overlay />);
