import { memo, useState } from 'react';
import { diffLines, statusText } from '../core/state';
import type { Tool } from '../core/types';

interface Props {
  tool: Tool;
  /** Each yes is for this one time only. */
  once?: boolean;
  onDecide: (approval: string, allow: boolean, remember: boolean) => void;
}

/** What Slave does for a local model says itself what it is. It only reads: a command is never named so,
 * whatever it begins with. */
const SAID = /^(Web|Notes|Evidence): /;
const named: Record<string, string> = { Web: 'Search', Notes: 'Notes', Evidence: 'Evidence' };
const verbs = { edit: 'Edit', run: 'Run', read: 'Read', send: 'Send', other: 'Use' };

/** Changes past this many lines open on demand, except while they wait for an answer. */
const SHORT = 40;

/** Drawn again only when its tool changes: a long chat has hundreds. */
export const ToolCard = memo(({ tool, once, onDecide }: Props) => {
  const { approval } = tool;
  const lines = tool.diff ? diffLines(tool.diff) : [];
  const [open, setOpen] = useState<boolean | null>(null);
  const said = tool.action === 'read' ? SAID.exec(tool.target)?.[1] : undefined;
  const waiting = tool.status === 'waiting';
  const shown = open ?? (waiting || (tool.action === 'edit' && lines.length <= SHORT));
  const more = lines.length > 0 || !!tool.output || tool.target.includes('\n');
  const added = lines.filter((l) => l.kind === 'add').length;
  const removed = lines.filter((l) => l.kind === 'del').length;
  // outside of the project each edit is asked for
  const inside = tool.target.split(', ').every((p) => !p.startsWith('/') && !p.split('/').includes('..'));

  return (
    <div className={`tool ${tool.status}`}>
      <button className="head" disabled={!more} aria-expanded={shown} onClick={() => setOpen(!shown)}>
        <span className="verb">{said ? named[said] : verbs[tool.action]}</span>
        {said ? <span className="said">{tool.target.replace(SAID, '')}</span> : <code>{shown ? tool.target : tool.target.split('\n')[0]}</code>}
        {tool.action === 'edit' && (
          <span className="count">
            <b className="add">+{added}</b> <b className="del">−{removed}</b>
          </span>
        )}
        <span className="status">{said === 'Evidence' ? (tool.status === 'done' ? 'Checked' : 'Look yourself') : statusText[tool.status]}</span>
      </button>
      {shown && lines.length > 0 && (
        <pre className="diff">
          {lines.map((line, n) => (
            <div key={n} className={line.kind}>
              {line.text || ' '}
            </div>
          ))}
        </pre>
      )}
      {shown && tool.output && <pre className="output">{tool.output}</pre>}
      {approval && (
        <div className="ask">
          <button className="primary" onClick={() => onDecide(approval, true, false)}>
            {tool.action === 'send' ? 'Send it' : 'Allow'}
          </button>
          {!once && (tool.action === 'run' || (tool.action === 'edit' && inside)) && (
            <button onClick={() => onDecide(approval, true, true)}>
              {tool.action === 'edit' ? 'Allow all edits in this chat' : 'Allow this command in this chat'}
            </button>
          )}
          <button onClick={() => onDecide(approval, false, false)}>Don't allow</button>
        </div>
      )}
    </div>
  );
});
