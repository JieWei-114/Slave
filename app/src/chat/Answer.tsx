import { type ReactNode, memo, useDeferredValue, useRef } from 'react';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { api, desktop } from '../core/bridge';
import { CopyButton } from '../ui/CopyButton';
import { type Source, evidence } from '../core/evidence';

/** Where an answer from the web is from. The page opens in the browser, to see for oneself. */
function Sources({ sources }: { sources: Source[] }) {
  return (
    <ol className="sources" aria-label="Where it is from">
      {sources.map((s, n) => (
        <li key={n}>
          <span className="n">{s.n}</span>
          <q>{s.quote}</q>
          <button className="ghost" title={s.url} onClick={() => (desktop.here ? void api.openPage(s.url).catch(() => {}) : window.open(s.url, '_blank', 'noopener'))}>
            {s.site}
          </button>
        </li>
      ))}
    </ol>
  );
}

/** While it is written, drawing it waits for typing and clicking; and the others of the chat stay as they are. */
export const Answer = memo(({ text }: { text: string }) => {
  const { said, sources } = evidence(useDeferredValue(text));
  return (
    <>
      <Words text={said} />
      {sources.length > 0 && <Sources sources={sources} />}
    </>
  );
});

function Code({ children }: { children?: ReactNode }) {
  const box = useRef<HTMLPreElement>(null);
  return (
    <div className="code">
      <pre ref={box}>{children}</pre>
      <CopyButton what="Copy this code" text={() => box.current?.textContent ?? ''} />
    </div>
  );
}

/** A link shows where it goes and does not leave the app; a picture is not fetched. */
const Words = memo(({ text }: { text: string }) => (
  <Markdown
    remarkPlugins={[remarkGfm]}
    components={{
      pre: ({ children }) => <Code>{children}</Code>,
      a: ({ href, children }) => (
        <span className="link" title={href}>
          {children}
        </span>
      ),
      img: ({ alt, src }) => <span className="link">{alt || String(src)}</span>,
    }}
  >
    {text}
  </Markdown>
));
