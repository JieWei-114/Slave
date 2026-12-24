import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useGrow } from '../ui/Fields';
import { Chosen, PictureButton } from './Pictures';
import { usePictures } from './usePictures';
import { MicButton } from '../voice/MicButton';
import { PAGES, type Page } from '../Sidebar';
import { expand } from '../core/state';
import type { Command } from '../core/types';

interface Props {
  running: boolean;
  /** The agent may not work in this folder. */
  closed: boolean;
  placeholder: string;
  /** There are helpers, so there can be a discussion. */
  team: boolean;
  commands: Command[];
  /** Who answers and who helps. */
  tools: ReactNode;
  onNew: () => void;
  onPage: (page: Page) => void;
  onStop: () => void;
  onError: (error: string) => void;
  /** Text brought in from another app, to ask about. */
  given: string;
  onGiven: () => void;
  /** The agent can look at pictures. */
  sees: boolean;
  onSend: (text: string, discuss: boolean, pictures: string[]) => Promise<boolean>;
}

interface Choice {
  name: string;
  about: string;
  /** Absent: it is put into the box, for the user to add to it. */
  act?: () => void;
}

const DISCUSS =
  "Each helper answers on its own, then they read and criticise each other's answers, and the agent of this chat concludes. Costs several times a normal message.";

export function Composer(props: Props) {
  const { running, closed, placeholder, team, commands, tools, onNew, onPage, onStop, onSend, onError, given, onGiven, sees } = props;
  const [draft, setDraft] = useState('');
  const [picked, setPicked] = useState(0);
  const [hidden, setHidden] = useState(false);
  const box = useGrow(draft);
  const { pictures, add, remove, clear } = usePictures(sees, onError);
  const empty = !draft.trim() && !pictures.length;
  const asked = useRef<number | null>(null);

  useEffect(() => {
    if (!given) return;
    onGiven();
    asked.current = draft.length;
    setDraft(`${draft}\n\n${given.trim().replace(/^/gm, '> ')}`);
  }, [given]);
  // the question goes before what it is about
  useLayoutEffect(() => {
    if (asked.current === null) return;
    box.current?.focus();
    box.current?.setSelectionRange(asked.current, asked.current);
    if (box.current) box.current.scrollTop = 0;
    asked.current = null;
  }, [draft]);

  const send = async (text: string, discuss: boolean) => {
    if ((!text.trim() && !pictures.length) || running || closed) return;
    if (!(await onSend(expand(text, commands), discuss, pictures))) return;
    setDraft('');
    clear();
  };

  const all: Choice[] = [
    ...commands.map((c) => ({ name: c.name, about: c.text })),
    ...(team ? [{ name: 'discuss', about: 'The helpers answer and argue first' }] : []),
    { name: 'new', about: 'A new chat in this folder', act: onNew },
    ...(Object.keys(PAGES) as (keyof typeof PAGES)[]).map((page) => ({
      name: page,
      about: `Open "${PAGES[page]}"`,
      act: () => onPage(page),
    })),
  ];
  const typed = /^\/(\S*)$/.exec(draft)?.[1]?.toLowerCase();
  const choices = typed === undefined || hidden ? [] : all.filter((c) => c.name.startsWith(typed));
  const at = Math.min(picked, choices.length - 1);

  const pick = (choice: Choice) => {
    setPicked(0);
    if (choice.act) {
      setDraft('');
      choice.act();
      return;
    }
    setDraft(`/${choice.name} `);
    box.current?.focus();
  };

  const submit = () => {
    const [, about] = /^\/discuss\s+([\s\S]+)/i.exec(draft) ?? [];
    void (about && team ? send(about, true) : send(draft, false));
  };

  return (
    <form
      className="composer"
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        void add(e.dataTransfer.files);
      }}
      onPaste={(e) => {
        // copied from a page, a picture comes with its text: then the text is meant
        if (e.clipboardData.getData('text/plain')) return;
        if (e.clipboardData.files.length) e.preventDefault();
        void add(e.clipboardData.files);
      }}
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      {choices.length > 0 && (
        <ul className="commands" role="listbox" aria-label="Commands">
          {choices.map((c, n) => (
            <li
              key={c.name}
              role="option"
              aria-selected={n === at}
              ref={(li) => {
                if (n === at) li?.scrollIntoView({ block: 'nearest' });
              }}
              // before the box loses the focus
              onMouseDown={(e) => {
                e.preventDefault();
                pick(c);
              }}
            >
              <b>/{c.name}</b> <span>{c.about}</span>
            </li>
          ))}
        </ul>
      )}
      <Chosen pictures={pictures} onRemove={remove} />
      <textarea
        aria-label="Message"
        autoFocus
        rows={1}
        ref={box}
        value={draft}
        placeholder={placeholder}
        onChange={(e) => {
          setDraft(e.target.value);
          setPicked(0);
          setHidden(false);
        }}
        onKeyDown={(e) => {
          // Enter also picks a word while typing Chinese: that one is not a send
          if (e.nativeEvent.isComposing || e.keyCode === 229) return;
          const choice = choices[at];
          if (choice && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
            e.preventDefault();
            const step = e.key === 'ArrowDown' ? 1 : -1;
            setPicked((at + step + choices.length) % choices.length);
          } else if (choice && (e.key === 'Tab' || e.key === 'Enter') && !e.shiftKey) {
            e.preventDefault();
            pick(choice);
          } else if (choice && e.key === 'Escape') {
            setHidden(true);
          } else if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            submit();
          }
        }}
      />
      <div className="bar">
        {tools}
        <PictureButton onAdd={(files) => void add(files)} />
        <MicButton
          onError={onError}
          onSetUp={() => onPage('voice')}
          onText={(text) => {
            setDraft((old) => (old && !/\s$/.test(old) ? `${old} ${text}` : old + text));
            box.current?.focus();
          }}
        />
        {running ? (
          <button type="button" className="stop" onClick={onStop}>
            Stop
          </button>
        ) : (
          <>
            {team && (
              <button type="button" title={DISCUSS} disabled={!draft.trim() || closed} onClick={() => void send(draft, true)}>
                Discuss
              </button>
            )}
            <button type="submit" className="primary" disabled={empty || closed}>
              Send
            </button>
          </>
        )}
      </div>
    </form>
  );
}
