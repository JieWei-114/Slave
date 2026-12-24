import { expect, test } from 'vitest';
import { spoken } from './spoken';

const ANSWER = `## 改好了

**login page** 现在是 \`dark mode\`。改在 /Users/x/app/src/Login.tsx，见 [说明](https://a.b/c)。

\`\`\`ts
const no = 'code';
\`\`\`

| a | b |
|---|---|
| 1 | 2 |

- 测试全过。
- 还没 push。`;

test('code, tables, addresses and marks are not read', () => {
  expect(spoken(ANSWER)).toBe('改好了\nlogin page 现在是 dark mode。改在 Login.tsx，见 说明。\n测试全过。\n还没 push。');
});

test('a short one ends with a whole sentence, and version numbers are not an end', () => {
  expect(spoken('Version 1.2 works. It is fast. Nothing else changed at all.', 32)).toBe('Version 1.2 works. It is fast.');
  expect(spoken('```\nnever closed')).toBe('');
});
