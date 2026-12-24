import { memo, useState } from 'react';
import { diffLines, statusText } from '../core/state';
import type { Tool } from '../core/types';

interface Props {
  tool: Tool;
  /** Each yes is for this one time only. */
  once?: boolean;
  onDecide: (approval: string, allow: boolean, remember: boolean) => void;
}

const verbs = { edit: 'Edit', run: 'Run', read: 'Read', other: 'Use' };

/** Changes past this many lines open on demand, except while they wait for an answer. */
const SHORT = 40;

/** Drawn again only when its tool changes: a long chat has hundreds. */
export const ToolCard = memo(({ tool, once, onDecide }: Props) => {
  const { approval } = tool;
  const lines = tool.diff ? diffLines(tool.diff) : [];
  const [open, setOpen] = useState<boolean | null>(null);
  const waiting = tool.status === 'waiting';
  const shown = open ?? (waiting || (tool.action === 'edit' && lines.length <= SHORT));
  const more = lines.length > 0 || !!tool.output || tool.target.includes('\n');
  const added = lines.filter((l) => l.kind === 'add').length;
  const removed = lines.filter((l) => l.kind === 'del').length;

  return (
    <div className={`tool ${tool.status}`}>
      <button className="head" disabled={!more} aria-expanded={shown} onClick={() => setOpen(!shown)}>
        <span className="verb">{verbs[tool.action]}</span>
        <code>{shown ? tool.target : tool.target.split('\n')[0]}</code>
        {tool.action === 'edit' && (
          <span className="count">
            <b className="add">+{added}</b> <b className="del">−{removed}</b>
          </span>
        )}
        <span className="status">{statusText[tool.status]}</span>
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
            Allow
          </button>
          {!once && (tool.action === 'edit' || tool.action === 'run') && (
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
