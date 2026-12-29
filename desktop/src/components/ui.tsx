import { useEffect, useId, useRef } from 'react';
import { holdKeyLabel, type Settings } from '../api';
import { keycaps } from '../keys';

export function Keycaps({
  shortcut,
  platform,
  size = 'md',
}: {
  shortcut: string;
  platform: string;
  size?: 'md' | 'lg';
}) {
  return (
    <span className={`keycaps ${size}`} role="img" aria-label={keycaps(shortcut, platform).join(' ')}>
      {keycaps(shortcut, platform).map((key, i) => (
        <kbd key={`${key}-${i}`} className={key.length > 2 ? 'wide' : undefined}>
          {key}
        </kbd>
      ))}
    </span>
  );
}

/** The keys to hold to talk: the single hold key when one is set, otherwise the shortcut. */
export function TalkKeys({
  settings,
  platform,
  size = 'md',
}: {
  settings: Settings;
  platform: string;
  size?: 'md' | 'lg';
}) {
  const single = holdKeyLabel(settings.holdKey, platform);
  if (!single) return <Keycaps shortcut={settings.dictateShortcut} platform={platform} size={size} />;
  return (
    <span className={`keycaps ${size}`} role="img" aria-label={single}>
      <kbd className="wide">{single}</kbd>
    </span>
  );
}

export function Toggle({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (value: boolean) => void;
  label: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className="toggle"
      onClick={() => onChange(!checked)}
    >
      <span />
    </button>
  );
}

/** One choice out of a few. Arrow keys move between them, like any group of radio buttons. */
export function Choice<T extends string>({
  label,
  value,
  options,
  onChange,
  className = 'segmented',
}: {
  label: string;
  value: T;
  options: { code: T; label: string; lang?: string }[];
  onChange: (value: T) => void;
  className?: string;
}) {
  const group = useRef<HTMLDivElement>(null);
  const chosen = Math.max(
    0,
    options.findIndex((o) => o.code === value),
  );
  const move = (event: React.KeyboardEvent) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
    if (!step) return;
    event.preventDefault();
    const next = (chosen + step + options.length) % options.length;
    onChange(options[next]!.code);
    group.current?.querySelectorAll<HTMLButtonElement>('[role=radio]')[next]?.focus();
  };
  return (
    <div className={className} role="radiogroup" aria-label={label} ref={group} onKeyDown={move}>
      {options.map((option, i) => (
        <button
          key={option.code}
          type="button"
          role="radio"
          aria-checked={option.code === value}
          tabIndex={i === chosen ? 0 : -1}
          lang={option.lang}
          onClick={() => onChange(option.code)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

/** A dialog in the app's own style. The keyboard stays inside it, and Esc closes it. */
export function Dialog({
  title,
  onClose,
  children,
  wide,
}: {
  title: string;
  onClose: () => void;
  children: React.ReactNode;
  wide?: boolean;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const id = useId();
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className={wide ? 'dialog wide' : 'dialog'}
      aria-labelledby={id}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
    >
      <h2 id={id}>{title}</h2>
      {children}
    </dialog>
  );
}

export function PageHead({ title, children }: { title: string; children?: React.ReactNode }) {
  return (
    <header className="page-head">
      <h1>{title}</h1>
      {children && <p>{children}</p>}
    </header>
  );
}

export function Row({
  title,
  detail,
  children,
}: {
  title: string;
  detail?: React.ReactNode;
  children: React.ReactNode;
}) {
  return (
    <div className="row">
      <div className="row-text">
        <p className="row-title">{title}</p>
        {detail && <p className="row-detail">{detail}</p>}
      </div>
      <div className="row-control">{children}</div>
    </div>
  );
}
