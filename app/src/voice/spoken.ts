/** What is worth hearing: no code, tables, addresses or marks. `most`: about how many characters. */
export function spoken(text: string, most = Infinity): string {
  const plain = text
    .replace(/^ *(```|~~~)[\s\S]*?(^ *\1.*$|$(?![\s\S]))/gm, '\n')
    .replace(/^ *\|.*$/gm, '')
    .replace(/^ *([-*_] *){3,}$/gm, '')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/https?:\/\/\S+/g, '')
    // of a path only the name of the file
    .replace(/(?:~|\.{1,2})?(?:\/[\w.@-]+){2,}\/?/g, (path) => path.split('/').filter(Boolean).at(-1) ?? '')
    .replace(/^ *(#+|>|[-*+]|\d+[.)]) +/gm, '')
    .replace(/[`*]|__|~~/g, '')
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)
    .join('\n');
  if (plain.length <= most) return plain;
  let short = '';
  for (const sentence of plain.match(/[^。！？!?.\n]+(?:[。！？!?\n]|\.(?!\S)|\.(?=\S)[^。！？!?.\n]*)*/g) ?? []) {
    if (short && short.length + sentence.length > most) break;
    short += sentence;
  }
  return short.slice(0, most * 2).trim();
}
