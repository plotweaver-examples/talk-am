import type { Learned } from '../api';
import { useApp } from '../context';

/** Offers to remember names the person just fixed. */
export function LearnOffer({ found, onDone }: { found: Learned[]; onDone: (word: string) => void }) {
  const { view, save } = useApp();
  if (found.length === 0) return null;

  const remember = async ({ word, heard }: Learned) => {
    const { words, soundsLike } = view.settings;
    const sounds = soundsLike[word] ?? [];
    await save({
      words: words.includes(word) ? words : [...words, word],
      soundsLike: heard && !sounds.includes(heard) ? { ...soundsLike, [word]: [...sounds, heard] } : soundsLike,
    });
    onDone(word);
  };

  return (
    <div className="learn" role="status">
      {found.map((item) => (
        <div key={item.word} className="learn-row">
          <p>
            Always write <strong lang="yo">{item.word}</strong>
            {item.heard ? (
              <>
                {' '}
                when I hear <span lang="yo">“{item.heard}”</span>?
              </>
            ) : (
              ' this way?'
            )}
          </p>
          <button className="button" onClick={() => void remember(item)}>
            Remember
          </button>
          <button className="text-button" aria-label={`Don't remember ${item.word}`} onClick={() => onDone(item.word)}>
            No
          </button>
        </div>
      ))}
    </div>
  );
}
