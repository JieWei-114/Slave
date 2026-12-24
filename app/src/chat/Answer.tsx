import { memo } from 'react';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';

/** A link shows where it goes and does not leave the app; a picture is not fetched. */
export const Answer = memo(({ text }: { text: string }) => (
  <Markdown
    remarkPlugins={[remarkGfm]}
    components={{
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
