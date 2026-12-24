import { useCallback, useLayoutEffect, useRef } from 'react';
import { Answer } from './Answer';
import { Composer } from './Composer';
import { api } from '../core/bridge';
import { MemberCard } from './MemberCard';
import { Popover } from '../ui/Popover';
import { ReadButton } from '../voice/ReadButton';
import { Pictures } from './Pictures';
import { SpentLine } from './SpentLine';
import { ACCESS, type View, add, folderName, grouped, summary, tokens, waits } from '../core/state';
import { ToolCard } from './ToolCard';
import type { Page } from '../Sidebar';
import type { Agent, Chat, Command, Item, Rule } from '../core/types';

interface Props {
  view: View;
  agents: Agent[];
  rules: Rule[];
  commands: Command[];
  /** An item to show. */
  target: string;
  onNew: () => void;
  onPage: (page: Page) => void;
  onAgent: (agent: string) => void;
  /** `discuss`: the helpers answer and argue first. */
  onSend: (text: string, discuss: boolean, pictures: string[]) => Promise<boolean>;
  onTeam: (team: string[]) => void;
  /** The steps of a helper that is done are wanted. */
  onSettle: (item: string, take: boolean) => Promise<void>;
  onMember: (chat: string) => void;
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
      label={share === null ? 'Details' : <span className={share >= 80 ? 'high' : ''}>Memory {share}%</span>}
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
            <dt>Memory</dt>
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

function TeamPicker({ chat, agents, rules, offline, disabled, onTeam, onPage }: {
  chat: Chat;
  agents: Agent[];
  rules: Rule[];
  offline: boolean;
  disabled: boolean;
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
        <button onClick={() => onPage('rules')}>Decide who does what</button>
    </Popover>
  );
}

export function ChatView(props: Props) {
  const { view, agents, rules, commands, target, onAgent, onTeam } = props;
  const { onSettle, onMember, onSend, onDecide, onStop, onNew, onPage, onError } = props;
  const { chat, items, running, access, status } = view;
  const offline = access === 'local';
  const agent = agents.find((a) => a.id === chat.agent);
  const closed = access === 'none' || (offline && !agent?.offline);
  const list = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  const waiting = waits(view);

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
  }, [target]);

  const decide = useRef(onDecide);
  decide.current = onDecide;
  const decideHere = useCallback(
    (approval: string, allow: boolean, remember: boolean) => decide.current(chat.id, approval, allow, remember),
    [chat.id],
  );

  const show = (item: Item) =>
    item.member ? (
      <MemberCard
        key={item.id}
        member={item.member}
        answer={item.text}
        thread={view.members[item.member.chat]}
        onOpen={onMember}
        onSettle={(take) => onSettle(item.id, take)}
        onDecide={onDecide}
      />
    ) : item.tool ? (
      <ToolCard key={item.id} tool={item.tool} onDecide={decideHere} />
    ) : (
      <div key={item.id} data-item={item.id} className={`item ${item.kind}${item.id === target ? ' target' : ''}`}>
        <Pictures names={item.pictures} load={(name) => api.picture(chat.id, name)} />
        {item.kind === 'text' ? <Answer text={item.text} /> : item.text}
        {item.kind === 'text' && !(running && item === items.at(-1)) && <ReadButton text={item.text} onError={onError} />}
      </div>
    );

  return (
    <div className={`chatview${items.length || running ? '' : ' fresh'}`}>
      <header>
        <h1 title={chat.title}>{chat.title || 'New chat'}</h1>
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
        }}
      >
        {grouped(items).map((row) =>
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
        {running && !waiting && <div className="working">{status ?? 'Working…'}</div>}
      </div>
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
              : 'Write a message, or / for commands'
        }
        team={chat.team.length > 0}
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
            {!agent?.offline && (
              <TeamPicker chat={chat} agents={agents} rules={rules} offline={offline} disabled={running} onTeam={onTeam} onPage={onPage} />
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
        sees={!agent?.offline}
        onSend={(text, discuss, pictures) => {
          atEnd.current = true;
          return onSend(text, discuss, pictures);
        }}
      />
    </div>
  );
}
