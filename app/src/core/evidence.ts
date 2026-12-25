export interface Source {
  n: string;
  quote: string;
  url: string;
  site: string;
}

const LINE = /^\W*(\d{1,2})\W{1,4}["“「『](.{4,3000})["”」』][^"“”]*?(https?:\/\/[^\s<>)\]）】]+)\W*$/;

/** An answer from the web ends with its evidence, a line each: number, quote, address. Gives the
 *  answer without them, and them. */
export function evidence(text: string): { said: string; sources: Source[] } {
  const lines = text.trimEnd().split('\n');
  const sources: Source[] = [];
  while (lines.length) {
    const line = lines.at(-1)!.trim();
    const found = LINE.exec(line);
    if (found) {
      const url = found[3]!.replace(/[.,。，]+$/, '');
      const site = URL.canParse(url) ? new URL(url).hostname.replace(/^www\./, '') : url;
      sources.unshift({ n: found[1]!, quote: found[2]!, url, site });
    } else if (line) break;
    lines.pop();
  }
  return sources.length ? { said: lines.join('\n').replace(/\n\W*(evidence|sources|证据|来源|引用)\W*$/i, ''), sources } : { said: text, sources };
}
