export interface Source {
  n: string;
  quote: string;
  url: string;
  site: string;
}

const HEAD = /^\W*(\d{1,2})\W{1,4}["“「『]/;
const LAST_QUOTE = /["”」』](?=[^"”」』]*$)/;
const ADDRESS = /https?:\/\/[^\s<>)\]）】]+/g;
/** No line of evidence is longer, and one that is would only take time. */
const LONGEST = 4000;

/** Number, quote, address. Taken apart one after the other: one expression for all of it tries every
 *  way to share out a long line, for seconds. */
function source(line: string): Source | undefined {
  if (line.length > LONGEST) return;
  const head = HEAD.exec(line);
  if (!head) return;
  const rest = line.slice(head[0].length);
  const end = LAST_QUOTE.exec(rest)?.index ?? -1;
  if (end < 4) return;
  const after = rest.slice(end + 1);
  const found = [...after.matchAll(ADDRESS)].find((m) => !/\w/.test(after.slice(m.index + m[0].length)));
  if (!found) return;
  const url = found[0].replace(/[.,。，]+$/, '');
  const site = URL.canParse(url) ? new URL(url).hostname.replace(/^www\./, '') : url;
  return { n: head[1]!, quote: rest.slice(0, end), url, site };
}

/** An answer from the web ends with its evidence, a line each. Gives the answer without it, and it. */
export function evidence(text: string): { said: string; sources: Source[] } {
  const lines = text.trimEnd().split('\n');
  const sources: Source[] = [];
  while (lines.length) {
    const line = lines.at(-1)!.trim();
    const found = source(line);
    if (found) sources.unshift(found);
    else if (line) break;
    lines.pop();
  }
  return sources.length ? { said: lines.join('\n').replace(/\n\W*(evidence|sources|证据|来源|引用)\W*$/i, ''), sources } : { said: text, sources };
}
