import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import { WebPanel, webOpen } from './WebPanel';
import { Answer } from './Answer';
import { Composer, type How, type Other } from './Composer';
import { api } from '../core/bridge';
import { MemberCard } from './MemberCard';
import { Popover } from '../ui/Popover';
import { ReadButton } from '../voice/ReadButton';
import { Pictures } from './Pictures';
import { Files } from './Files';
import { SpentLine } from './SpentLine';
import { ACCESS, type View, add, drawnFrom, folderName, grouped, summary, tokens, waits } from '../core/state';
import { ToolCard } from './ToolCard';
import { CopyButton } from '../ui/CopyButton';
import { Guard } from '../ui/Guard';
import type { Page } from '../Sidebar';
import type { Agent, Chat, Command, Item, Rule, Team } from '../core/types';

interface Props {
  view: View;
  agents: Agent[];
  rules: Rule[];
  commands: Command[];
  /** An item to show. */
  target: string;
  /** Counts what was clicked: the same place is gone to again. */
  click: number;
  onNew: () => void;
  onPage: (page: Page) => void;
  onRename: (title: string) => void;
  onAgent: (agent: string) => void;
  onSend: (text: string, how: How, pictures: string[], files: number[]) => Promise<boolean>;
  onTeam: (team: string[]) => void;
  teams: Team[];
  /** This team works here from now on. */
  onSaved: (team: Team) => void;
  /** The steps of a helper that is done are wanted. */
  onSettle: (item: string, take: boolean) => Promise<unknown>;
  /** Takes a change out of the folder again. */
  onUndo: (item: string) => Promise<unknown>;
  onMember: (chat: string) => void;
  onVisit: (chat: string) => void;
  /** All chats of the user. */
  chats: Chat[];
  onDecide: (chat: string, approval: string, allow: boolean, remember: boolean) => void;
  onStop: () => void;
  onError: (error: string) => void;
  /** Text brought in from another app. */
  given: string;
  onGiven: () => void;
}

/** What is known of this chat but seldom needed. */
function Details({ view }: { view: View }) {
  const { chat, items } = view;
  const { context_used: used, context_window: size, model } = chat.usage;
  const helped = items.flatMap((i) => (i.member?.spent ? [i.member.spent] : []));
  const share = used != null && size ? Math.round((used / size) * 100) : null;
  return (
    <Popover
      className="right"
      title="About this chat"
      label={share === null ? 'Details' : <span className={share >= 80 ? 'high' : ''}>Context {share}%</span>}
    >
      <dl>
        <dt>Folder</dt>
        <dd>{chat.project}</dd>
        {model && (
          <>
            <dt>Model</dt>
            <dd>{model}</dd>
          </>
        )}
        {used != null && (
          <>
            <dt>Context</dt>
            <dd title="How much of the conversation the agent holds">
              {tokens(used)}
              {size ? ` of ${tokens(size)}` : ''} tokens
            </dd>
          </>
        )}
        {chat.spent && (
          <>
            <dt>{helped.length ? 'Lead used' : 'Used'}</dt>
            <dd>
              <SpentLine spent={chat.spent} />
            </dd>
          </>
        )}
        {helped.length > 0 && (
          <>
            <dt>Helpers used</dt>
            <dd>
              <SpentLine spent={helped.reduce(add)} />
            </dd>
          </>
        )}
      </dl>
    </Popover>
  );
}

function TeamPicker({ chat, agents, rules, teams, offline, disabled, onTeam, onSaved, onPage }: {
  chat: Chat;
  agents: Agent[];
  rules: Rule[];
  teams: Team[];
  offline: boolean;
  disabled: boolean;
  onSaved: (team: Team) => void;
  onTeam: (team: string[]) => void;
  onPage: (page: Page) => void;
}) {
  const usable = (a: Agent) => a.installed && (!offline || a.offline);
  const inRules = new Set(rules.flatMap((r) => (r.check ? [...r.agents, r.check] : r.agents)));
  const all = agents.filter((a) => inRules.has(a.id) && usable(a)).map((a) => a.id);
  const names = agents.filter((a) => chat.team.includes(a.id)).map((a) => a.name);
  return (
    <Popover
      className="up"
      title="Agents this one may give parts of the work to"
      label={names.length ? `Helpers: ${names.join(', ')}` : '+ Helpers'}
    >
        <h3>Helpers</h3>
        <p>
          The agent stays in charge, and gives parts of the work to those you tick: one reads many files, say, and
          another checks the result. Each uses its own plan. Tick none and it works alone.
        </p>
        {agents.map((a) => (
          <label key={a.id}>
            <input
              type="checkbox"
              checked={chat.team.includes(a.id)}
              disabled={disabled || (!chat.team.includes(a.id) && !usable(a))}
              onChange={(e) =>
                onTeam(e.target.checked ? [...chat.team, a.id] : chat.team.filter((id) => id !== a.id))
              }
            />
            {a.name}
          </label>
        ))}
        <button disabled={disabled || !all.length} onClick={() => onTeam(all)}>
          Everyone in "Who does what"
        </button>
        {!offline &&
          teams.map((team) => (
            <button key={team.id} title={team.about} disabled={disabled} onClick={() => onSaved(team)}>
              Team {team.name}
            </button>
          ))}
        <button onClick={() => onPage('teams')}>Put teams together</button>
    </Popover>
  );
}

/** The chat's name; press it to give another. */
function Title({ title, onRename }: { title: string; onRename: (title: string) => void }) {
  const [draft, setDraft] = useState<string | null>(null);
  const done = (keep: boolean) => {
    if (keep && draft?.trim() && draft.trim() !== title) onRename(draft);
    setDraft(null);
  };
  if (draft === null)
    return (
      <h1 title={title}>
        {title ? (
          <button className="ghost" title="Rename this chat" onClick={() => setDraft(title)}>
            {title}
          </button>
        ) : (
          'New chat'
        )}
      </h1>
    );
  return (
    <input
      className="rename"
      aria-label="Name of this chat"
      autoFocus
      maxLength={120}
      value={draft}
      onFocus={(e) => e.target.select()}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={() => done(true)}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing) return;
        if (e.key === 'Enter') done(true);
        if (e.key === 'Escape') done(false);
      }}
    />
  );
}

/** So many items are drawn at first, and as many more each time the top comes near. */
const AT_ONCE = 200;

export function ChatView(props: Props) {
  const { view, agents, rules, commands, target, click, onAgent, onTeam } = props;
  const { onSettle, onMember, onSend, onDecide, onStop, onNew, onPage, onRename, onError } = props;
  const { chat, items, running, access, status } = view;
  const offline = access === 'local';
  const agent = agents.find((a) => a.id === chat.agent);
  const closed = access === 'none' || (offline && !agent?.offline);
  const list = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  /** The user reads further up. */
  const [above, setAbove] = useState(false);
  const waiting = waits(view);
  // a long chat would take a second to draw: its end first, and what is before it as it is scrolled to
  const [first, setFirst] = useState(() => Math.max(items.length - AT_ONCE, 0));
  const from = drawnFrom(first, target ? items.findIndex((i) => i.id === target) : first);
  if (from !== first) setFirst(from);
  const below = useRef<number | null>(null);
  const earlier = () => {
    if (!first || !list.current || below.current !== null) return;
    below.current = list.current.scrollHeight - list.current.scrollTop;
    setFirst(Math.max(first - AT_ONCE, 0));
  };
  // what is being read stays where it is
  useLayoutEffect(() => {
    if (below.current !== null && list.current) list.current.scrollTop = list.current.scrollHeight - below.current;
    below.current = null;
  }, [first]);
  // those of this folder first; one without a title was never written in
  const others: Other[] = props.chats
    .filter((c) => !c.parent && c.title && c.id !== chat.id)
    .sort((a, b) => Number(b.project === chat.project) - Number(a.project === chat.project))
    .map((c) => ({ id: c.id, title: c.title, about: `${folderName(c.project)} · ${agents.find((a) => a.id === c.agent)?.name ?? c.agent}` }));

  // follows the answer, unless the user scrolled up to read
  useLayoutEffect(() => {
    if (atEnd.current && list.current) list.current.scrollTop = list.current.scrollHeight;
  }, [items, running, view.members]);

  // a search led to this item, or to the helper that said it
  useLayoutEffect(() => {
    const place = target && list.current?.querySelector(`[data-item="${CSS.escape(target)}"]`);
    if (!place) return;
    atEnd.current = false;
    place.scrollIntoView({ block: 'center' });
  }, [target, click]);

  const decide = useRef(onDecide);
  decide.current = onDecide;
  const decideHere = useCallback(
    (approval: string, allow: boolean, remember: boolean) => decide.current(chat.id, approval, allow, remember),
    [chat.id],
  );

  const show = (item: Item) => (
    <Guard key={item.id} instead={<div className="item">{item.text || 'This step could not be shown.'}</div>}>
      {draw(item)}
    </Guard>
  );
  const draw = (item: Item) =>
    item.member ? (
      <MemberCard
        key={item.id}
        member={item.member}
        answer={item.text}
        thread={view.members[item.member.chat]}
        onOpen={onMember}
        onVisit={props.onVisit}
        onSettle={(take) => onSettle(item.id, take)}
        onUndo={() => props.onUndo(item.id)}
        onDecide={onDecide}
      />
    ) : item.tool ? (
      <ToolCard key={item.id} tool={item.tool} onDecide={decideHere} />
    ) : (
      <div key={item.id} data-item={item.id} className={`item ${item.kind}${item.id === target ? ' target' : ''}`}>
        <Pictures names={item.pictures} load={(name) => api.picture(chat.id, name)} />
        <Files files={item.files} onKeep={(file) => api.fileKeep(chat.id, item.id, file).catch((e) => onError(String(e)))} />
        {item.kind === 'text' ? <Answer text={item.text} /> : item.text}
        {item.kind === 'text' && !(running && item === items.at(-1)) && (
          <>
            <ReadButton text={item.text} onError={onError} />
            <CopyButton className="read" what="Copy this answer" text={() => item.text} />
          </>
        )}
      </div>
    );

  const web = webOpen.use(chat.id);
  return (
    <div className="beside">
    <div className={`chatview${items.length || running ? '' : ' fresh'}`}>
      <header>
        <Title title={chat.title} onRename={onRename} />
        <button className="ghost folder" title={`${chat.project}. Who may see it: ${ACCESS[access].name}`} onClick={() => onPage('folders')}>
          {folderName(chat.project)}
          {access !== 'all' && <span className={`badge ${access}`}>{ACCESS[access].name}</span>}
        </button>
        <Details view={view} />
      </header>
      <div
        className="items"
        ref={list}
        onScroll={(e) => {
          const { scrollTop, scrollHeight, clientHeight } = e.currentTarget;
          atEnd.current = scrollHeight - scrollTop - clientHeight < 40;
          setAbove(scrollHeight - scrollTop - clientHeight > clientHeight / 2);
          if (scrollTop < clientHeight) earlier();
        }}
      >
        {grouped(first ? items.slice(first) : items).map((row) =>
          Array.isArray(row) ? (
            <details key={row[0]?.id} className="group">
              <summary>{summary(row)}</summary>
              {row.map(show)}
            </details>
          ) : (
            show(row)
          ),
        )}
        {!items.length && !running && <h2>What should it do in {folderName(chat.project)}?</h2>}
        {running && !waiting && <div className="working" role="status">{status ?? 'Working…'}</div>}
      </div>
      {above && (
        <div className="latest">
          <button
            onClick={() => {
              atEnd.current = true;
              list.current?.scrollTo({ top: list.current.scrollHeight });
            }}
          >
            {waiting ? 'It waits for you ↓' : 'Latest ↓'}
          </button>
        </div>
      )}
      <Composer
        running={running}
        closed={closed}
        placeholder={
          waiting
            ? 'Answer the question above first'
            : closed
              ? access === 'none'
                ? 'No agent may see this folder. Change it in Settings, Folders.'
                : 'Only an agent on this Mac may see this folder. Pick one below.'
              : others.length
                ? 'Write a message, / for commands, @ to ask another chat'
                : 'Write a message, or / for commands'
        }
        team={chat.team.length > 0}
        others={others}
        tools={
          <>
            <select
              aria-label="Agent of this chat"
              title="Who answers. Another agent goes on from here: it is given what was said so far."
              value={chat.agent}
              disabled={running}
              onChange={(e) => onAgent(e.target.value)}
            >
              {!agents.some((a) => a.id === chat.agent) && <option>{chat.agent}</option>}
              {agents.map((a) => (
                <option key={a.id} value={a.id} disabled={!a.installed || (offline && !a.offline)}>
                  {a.installed ? a.name : `${a.name} (not installed)`}
                </option>
              ))}
            </select>
            {agent?.leads !== false && (
              <TeamPicker chat={chat} agents={agents} rules={rules} teams={props.teams} offline={offline} disabled={running} onTeam={onTeam} onSaved={props.onSaved} onPage={onPage} />
            )}
          </>
        }
        commands={commands}
        onNew={onNew}
        onPage={onPage}
        onStop={onStop}
        onError={onError}
        given={props.given}
        onGiven={props.onGiven}
        sees={agent?.sees ?? true}
        chat={chat.id}
        onSend={(text, how, pictures, files) => {
          atEnd.current = true;
          return onSend(text, how, pictures, files);
        }}
      />
    </div>
    {web && <WebPanel chat={chat.id} onPage={onPage} />}
    </div>
  );
}
