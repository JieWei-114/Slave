import { useState } from 'react';
import { Answer } from './Answer';
import { SpentLine } from './SpentLine';
import { type Thread, statusText, turnOf } from '../core/state';
import { ToolCard } from './ToolCard';
import type { Member } from '../core/types';

interface Props {
  member: Member;
  answer: string;
  /** Its steps, when they are known. */
  thread?: Thread;
  onOpen: (chat: string) => void;
  /** Each yes is for this one time only. */
  once?: boolean;
  onDecide: (chat: string, approval: string, allow: boolean, remember: boolean) => void;
}

/** A helper at work: closed, it shows its task and whatever waits for the user. */
export function MemberCard({ member, answer, thread, once, onOpen, onDecide }: Props) {
  const [open, setOpen] = useState(false);
  const known = turnOf(thread, member.turn);
  const steps = (known ?? []).filter((i) => i.tool || i.kind === 'error');
  const shown = open ? steps : steps.filter((i) => i.tool?.status === 'waiting');
  const working = member.status === 'running';
  const waiting = steps.some((i) => i.tool?.status === 'waiting');
  const doing = thread?.running && known?.length ? (thread.status ?? (steps.length ? `${steps.length} steps` : 'Working…')) : 'Waiting for its turn';

  return (
    <div className={`tool member ${waiting ? 'waiting' : member.status}`}>
      <button
        className="head"
        aria-expanded={open}
        onClick={() => {
          if (!open && !known) onOpen(member.chat);
          setOpen(!open);
        }}
      >
        <span className="verb">
          {member.agent}
          {member.note && <small> {member.note}</small>}
        </span>
        <span className="task">{open ? member.task : member.task.split('\n')[0]}</span>
        {member.changes && <span className="count">may edit</span>}
        {!working && <SpentLine spent={member.spent} />}
        <span className="status">
          {waiting ? statusText.waiting : working ? doing : statusText[member.status]}
        </span>
      </button>
      {shown.length > 0 && (
        <div className="steps">
          {shown.map((item) =>
            item.tool ? (
              <ToolCard
                key={item.id}
                tool={item.tool}
                once={once}
                onDecide={(...decision) => onDecide(member.chat, ...decision)}
              />
            ) : (
              <div key={item.id} className="item error">
                {item.text}
              </div>
            ),
          )}
        </div>
      )}
      {open && answer && (
        <div className="answer item text">
          <Answer text={answer} />
        </div>
      )}
    </div>
  );
}
