import { type ReactNode, useLayoutEffect, useRef, useState } from 'react';
import { Answer } from '../chat/Answer';
import { MemberCard } from '../chat/MemberCard';
import { type View, expand, folderName, waits } from '../core/state';
import { ToolCard } from '../chat/ToolCard';
import type { Agent, Command } from '../core/types';

interface Props {
  view: View;
  agents: Agent[];
  commands: Command[];
  banner: ReactNode;
  onBack: () => void;
  onDecide: (chat: string, approval: string, allow: boolean) => void;
  onMember: (chat: string) => void;
  onSettle: (item: string, take: boolean) => Promise<void>;
  onSend: (text: string, discuss: boolean) => Promise<boolean>;
  onStop: () => void;
}

export function ChatPage(props: Props) {
  const { view, agents, commands, banner, onBack, onDecide, onMember, onSettle, onSend, onStop } = props;
  const { chat, items, running, access, status, members } = view;
  const agent = agents.find((a) => a.id === chat.agent);
  const closed = access === 'none' || (access === 'local' && agent !== undefined && !agent.offline);
  const [draft, setDraft] = useState('');
  const [sending, setSending] = useState(false);
  const list = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  useLayoutEffect(() => {
    if (atEnd.current && list.current) list.current.scrollTop = list.current.scrollHeight;
  }, [items, running, members]);

  const send = async (discuss: boolean) => {
    if (!draft.trim() || running || closed || sending) return;
    atEnd.current = true;
    setSending(true);
    if (await onSend(expand(draft, commands), discuss)) setDraft('');
    setSending(false);
  };
  const empty = !draft.trim() || closed || sending;

  return (
    <div className="phone">
      <header>
        <button className="ghost" aria-label="Back to all chats" onClick={onBack}>
          ‹
        </button>
        <div>
          <b>{chat.title || 'New chat'}</b>
          <small>
            {agent?.name ?? chat.agent} · {folderName(chat.project)}
          </small>
        </div>
        {running && (
          <button className="stop" onClick={onStop}>
            Stop
          </button>
        )}
      </header>
      {banner}
      <div
        className="items"
        ref={list}
        onScroll={(e) => {
          const { scrollTop, scrollHeight, clientHeight } = e.currentTarget;
          atEnd.current = scrollHeight - scrollTop - clientHeight < 60;
        }}
      >
        {items.map((item) =>
          item.member ? (
            <MemberCard
              key={item.id}
              once
              member={item.member}
              answer={item.text}
              thread={members[item.member.chat]}
              onOpen={onMember}
              onSettle={(take) => onSettle(item.id, take)}
              onDecide={onDecide}
            />
          ) : item.tool ? (
            <ToolCard key={item.id} once tool={item.tool} onDecide={(approval, allow) => onDecide(chat.id, approval, allow)} />
          ) : (
            <div key={item.id} className={`item ${item.kind}`}>
              {item.kind === 'text' ? <Answer text={item.text} /> : item.text}
            </div>
          ),
        )}
        {running && !waits(view) && <div className="working">{status ?? 'Working…'}</div>}
      </div>
      {!running && (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void send(false);
          }}
        >
          <textarea
            aria-label="Message"
            rows={2}
            value={draft}
            placeholder={closed ? 'This agent may not see this folder. Change it on the Mac.' : 'What should it do?'}
            onChange={(e) => setDraft(e.target.value)}
          />
          {chat.team.length > 0 && (
            <button type="button" disabled={empty} onClick={() => void send(true)}>
              Discuss
            </button>
          )}
          <button className="primary" disabled={empty}>
            Send
          </button>
        </form>
      )}
    </div>
  );
}
