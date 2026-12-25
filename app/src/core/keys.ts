/** Keys that can be chosen for use in any app, and how they are written on a Mac. */
export const KEYS: Record<string, string> = {
  'Alt+Space': '⌥ Space',
  'Alt+Shift+Space': '⌥ ⇧ Space',
  'Control+Shift+Space': '⌃ ⇧ Space',
  'Control+Alt+KeyS': '⌃ ⌥ S',
  'Control+Alt+KeyR': '⌃ ⌥ R',
  'Control+Alt+KeyA': '⌃ ⌥ A',
};

export const ANYWHERE = [
  { id: 'keys_speak', name: 'Speak', about: 'Press, speak, press again: the words are typed where the cursor is, and not sent' },
  { id: 'keys_read', name: 'Read what is selected', about: 'Press again, or Esc, to stop' },
  { id: 'keys_ask', name: 'Ask about what is selected', about: 'Opens a new chat with the text in the message box. You add your question and send it' },
] as const;

/** In Slave's own window. */
export const HERE: [name: string, keys: string][] = [
  ['Send', 'Return'],
  ['New line', '⇧ Return'],
  ['Commands and pages', '/'],
  ['Ask another chat', '@'],
  ['Add a picture you copied', '⌘ V'],
  ['Drop what you are saying', 'Esc'],
  ['New chat in this folder', '⌘ N'],
  ['Show or hide the chats', '⌘ B'],
  ['Settings', '⌘ ,'],
  ['This guide', '⌘ /'],
];
