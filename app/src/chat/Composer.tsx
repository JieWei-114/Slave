import { type ReactNode, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useGrow } from '../ui/Fields';
import { api } from '../core/bridge';
import { AttachButton, Uploads } from './Files';
import { Chosen } from './Pictures';
import { useFiles } from './useFiles';
import { usePictures } from './usePictures';
import { asked as askedChat, going, words } from './keep';
import { WebButton } from './WebPanel';
import { MicButton } from '../voice/MicButton';
import { PAGES, type Page } from '../Sidebar';
import { expand } from '../core/state';
import type { Command } from '../core/types';

interface Props {
  chat: string;
  running: boolean;
  /** The agent may not work in this folder. */
  closed: boolean;
  placeholder: string;
  /** There are helpers, so there can be a discussion. */
  team: boolean;
  /** The user's other chats, which can be asked with @. */
  others: Other[];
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
  onSend: (text: string, how: How, pictures: string[], files: number[]) => Promise<boolean>;
}

/** Answered at once, after a discussion of the helpers, or after this other chat was asked. */
export type How = 'send' | 'discuss' | { chat: string };

export interface Other {
  id: string;
  title: string;
  /** Its folder and its agent. */
  about: string;
}

interface Choice {
  key: string;
  name: string;
  about: string;
  /** Absent: it is put into the box, for the user to add to it. */
  act?: () => void;
}

export function Composer(props: Props) {
  const { running, closed, placeholder, team, others, commands, tools, onNew, onPage, onStop, onSend, onError, given, onGiven, sees } = props;
  const draft = words.use(props.chat);
  const setDraft = (text: string) => words.set(props.chat, () => text);
  const sending = going.use(props.chat);
  const [picked, setPicked] = useState(0);
  const chosen = askedChat.use(props.chat);
  const setChosen = (id: string) => askedChat.set(props.chat, () => id);
  // it may have been deleted meanwhile
  const other = others.find((c) => c.id === chosen);
  const [hidden, setHidden] = useState(false);
  const box = useGrow(draft);
  const { pictures, add: addPictures, remove, sent: picturesSent, ready } = usePictures(props.chat, onError);
  const files = useFiles(props.chat, api, onError);
  const waits = !files.ready || !ready || sending;
  const empty = (!draft.trim() && !pictures.length && !files.files.length) || waits;
  const add = (chosen: Iterable<File>) => {
    const all = [...chosen];
    // one that cannot see pictures gets what Conduit reads in them
    const picture = (file: File) => sees && file.type.startsWith('image/');
    void addPictures(all.filter(picture));
    files.add(all.filter((file) => !picture(file)));
  };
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

  const send = async (text: string, how: How) => {
    if (empty || running || closed) return;
    const these = files.files;
    going.set(props.chat, () => true);
    const went = await onSend(expand(text, commands), how, pictures, files.ids);
    going.set(props.chat, () => false);
    if (!went) return;
    setChosen('');
    // what was written meanwhile stays
    words.set(props.chat, (now) => (now === draft ? '' : now));
    picturesSent(pictures);
    files.sent(these);
  };

  const all: Choice[] = [
    ...commands.map((c) => ({ key: c.name, name: `/${c.name}`, about: c.text, act: undefined })),
    ...(team ? [{ key: 'discuss', name: '/discuss', about: 'The helpers answer and argue first' }] : []),
    { key: 'new', name: '/new', about: 'A new chat in this folder', act: onNew },
    ...(Object.keys(PAGES) as (keyof typeof PAGES)[]).map((page) => ({
      key: page,
      name: `/${page}`,
      about: `Open "${PAGES[page]}"`,
      act: () => onPage(page),
    })),
  ];
  const typed = /^\/(\S*)$/.exec(draft)?.[1]?.toLowerCase();
  // the word being written, when it names a chat
  const naming = /(?:^|\s)@([^\s@]*)$/.exec(draft)?.[1]?.toLowerCase();
  const chats = (word: string): Choice[] =>
    others
      .filter((c) => c.title.toLowerCase().includes(word))
      .slice(0, 30)
      .map((c) => ({
        key: c.id,
        name: c.title,
        about: c.about,
        act: () => {
          setChosen(c.id);
          setDraft(draft.slice(0, draft.length - word.length - 1));
          box.current?.focus();
        },
      }));
  const named = naming === undefined ? [] : chats(naming);
  const choices = hidden ? [] : typed !== undefined ? all.filter((c) => c.key.startsWith(typed)) : named;
  const at = Math.min(picked, choices.length - 1);

  const pick = (choice: Choice) => {
    setPicked(0);
    if (choice.act) {
      setDraft('');
      choice.act();
      return;
    }
    setDraft(`${choice.name} `);
    box.current?.focus();
  };

  const submit = () => {
    const [, about] = /^\/discuss\s+([\s\S]+)/i.exec(draft) ?? [];
    void (about && team ? send(about, 'discuss') : send(draft, other ? { chat: other.id } : 'send'));
  };

  return (
    <form
      className="composer"
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        add(e.dataTransfer.files);
      }}
      onPaste={(e) => {
        // copied from a page, a picture comes with its text: then the text is meant
        if (e.clipboardData.getData('text/plain')) return;
        if (e.clipboardData.files.length) e.preventDefault();
        add(e.clipboardData.files);
      }}
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      {choices.length > 0 && (
        <ul id="choices" className="commands" role="listbox" aria-label={typed === undefined ? 'Your other chats' : 'Commands'}>
          {choices.map((c, n) => (
            <li
              key={c.key}
              id={`choice-${n}`}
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
              <b>{c.name}</b> <span>{c.about}</span>
            </li>
          ))}
        </ul>
      )}
      {other && (
        <div className="asks">
          <span>
            Ask <b>{other.title}</b> <small>{other.about}</small>
          </span>
          <button type="button" className="ghost" aria-label="Do not ask that chat" onClick={() => setChosen('')}>
            ×
          </button>
        </div>
      )}
      <Chosen pictures={pictures} onRemove={remove} />
      <Uploads files={files.files} onRemove={files.remove} onSetUp={() => onPage('conduit')} />
      <textarea
        aria-label="Message"
        autoFocus
        rows={1}
        aria-autocomplete="list"
        aria-controls={choices.length ? 'choices' : undefined}
        aria-activedescendant={choices.length ? `choice-${at}` : undefined}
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
          } else if (other && !draft && e.key === 'Backspace') {
            setChosen('');
          } else if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault();
            submit();
          }
        }}
      />
      <div className="bar">
        {tools}
        <AttachButton onAdd={add} />
        <WebButton chat={props.chat} />
        <MicButton
          onError={onError}
          onSetUp={() => onPage('voice')}
          onText={(text) => {
            words.set(props.chat, (old) => (old && !/\s$/.test(old) ? `${old} ${text}` : old + text));
            box.current?.focus();
          }}
        />
        {running ? (
          <button type="button" className="stop" onClick={onStop}>
            Stop
          </button>
        ) : (
          <button type="submit" className="primary" disabled={empty || closed || (!!other && !draft.trim())}>
            {sending ? 'Sending…' : other ? 'Ask' : 'Send'}
          </button>
        )}
      </div>
    </form>
  );
}
