import type { KeyboardEvent as ReactKeyboardEvent } from 'react';

export type ShortcutScope = 'global' | 'workspace' | 'composer' | 'settings';
export type ShortcutGroup = 'composer' | 'navigation' | 'tools';

export type ShortcutId =
  | 'appendSend'
  | 'stopTask'
  | 'focusComposer'
  | 'openModelPicker'
  | 'toggleVoice'
  | 'openContextInspector'
  | 'newSession'
  | 'toggleLeftSidebar'
  | 'toggleRightSidebar'
  | 'toggleSettings'
  | 'searchSettings'
  | 'toolReview'
  | 'toolTerminal'
  | 'toolBrowser'
  | 'toolFiles'
  | 'toolProcess'
  | 'toolAgents';

export type ShortcutBindings = Record<ShortcutId, string>;

export interface ShortcutDefinition {
  id: ShortcutId;
  group: ShortcutGroup;
  scope: ShortcutScope;
  name: string;
  hint: string;
  defaultKey: string;
}

export const SHORTCUT_GROUPS: readonly { id: ShortcutGroup; title: string }[] = [
  { id: 'composer', title: '对话与输入' },
  { id: 'navigation', title: '会话与界面' },
  { id: 'tools', title: '工具工作区' },
];

export const SHORTCUT_DEFINITIONS: readonly ShortcutDefinition[] = [
  {
    id: 'appendSend',
    group: 'composer',
    scope: 'composer',
    name: '直接追加发送',
    hint: '任务运行中直接追加到当前轮（含附件、引用与提示命令；带 Skill 仍需下一轮）',
    defaultKey: 'Ctrl+Enter',
  },
  {
    id: 'stopTask',
    group: 'composer',
    scope: 'workspace',
    name: '停止当前任务',
    hint: '停止当前会话中正在运行的任务',
    defaultKey: 'Ctrl+.',
  },
  {
    id: 'focusComposer',
    group: 'composer',
    scope: 'workspace',
    name: '聚焦输入框',
    hint: '把光标移回当前会话的消息输入框',
    defaultKey: 'Ctrl+L',
  },
  {
    id: 'openModelPicker',
    group: 'composer',
    scope: 'workspace',
    name: '切换模型',
    hint: '打开当前会话的模型选择菜单',
    defaultKey: 'Ctrl+Shift+M',
  },
  {
    id: 'toggleVoice',
    group: 'composer',
    scope: 'workspace',
    name: '语音输入',
    hint: '开始或结束当前输入框的语音听写',
    defaultKey: 'Alt+V',
  },
  {
    id: 'openContextInspector',
    group: 'composer',
    scope: 'workspace',
    name: '查看上下文占用',
    hint: '打开当前会话的提示词与上下文检查',
    defaultKey: 'Ctrl+Shift+K',
  },
  {
    id: 'newSession',
    group: 'navigation',
    scope: 'global',
    name: '新建会话',
    hint: '在当前工作区新建一个空白会话',
    defaultKey: 'Ctrl+N',
  },
  {
    id: 'toggleLeftSidebar',
    group: 'navigation',
    scope: 'workspace',
    name: '折叠 / 展开工作区栏',
    hint: '切换左侧工作区与会话列表栏',
    defaultKey: 'Ctrl+B',
  },
  {
    id: 'toggleRightSidebar',
    group: 'navigation',
    scope: 'workspace',
    name: '折叠 / 展开工具栏',
    hint: '切换右侧工具工作区',
    defaultKey: 'Ctrl+Alt+B',
  },
  {
    id: 'toggleSettings',
    group: 'navigation',
    scope: 'global',
    name: '打开 / 返回设置',
    hint: '在会话界面与设置页面之间切换',
    defaultKey: 'Ctrl+,',
  },
  {
    id: 'searchSettings',
    group: 'navigation',
    scope: 'settings',
    name: '搜索设置',
    hint: '在设置页面聚焦右上角设置搜索框',
    defaultKey: 'Ctrl+F',
  },
  {
    id: 'toolReview',
    group: 'tools',
    scope: 'workspace',
    name: '审查',
    hint: '打开或切换到右侧审查面板',
    defaultKey: 'Ctrl+Shift+G',
  },
  {
    id: 'toolTerminal',
    group: 'tools',
    scope: 'workspace',
    name: '终端',
    hint: '打开或切换到右侧终端面板',
    defaultKey: 'Ctrl+`',
  },
  {
    id: 'toolBrowser',
    group: 'tools',
    scope: 'workspace',
    name: '浏览器',
    hint: '打开或切换到右侧浏览器面板',
    defaultKey: 'Ctrl+T',
  },
  {
    id: 'toolFiles',
    group: 'tools',
    scope: 'workspace',
    name: '文件',
    hint: '打开或切换到右侧文件面板',
    defaultKey: 'Ctrl+P',
  },
  {
    id: 'toolProcess',
    group: 'tools',
    scope: 'workspace',
    name: '进程',
    hint: '打开或切换到右侧进程面板',
    defaultKey: 'Alt+P',
  },
  {
    id: 'toolAgents',
    group: 'tools',
    scope: 'workspace',
    name: '多 Agent',
    hint: '打开或切换到右侧多 Agent 面板',
    defaultKey: 'Alt+A',
  },
];

export const DEFAULT_SHORTCUTS: ShortcutBindings = Object.fromEntries(
  SHORTCUT_DEFINITIONS.map((def) => [def.id, def.defaultKey]),
) as ShortcutBindings;

export const SHORTCUT_BY_ID: Record<ShortcutId, ShortcutDefinition> = Object.fromEntries(
  SHORTCUT_DEFINITIONS.map((def) => [def.id, def]),
) as Record<ShortcutId, ShortcutDefinition>;

export const RESERVED_SHORTCUTS = new Set([
  'Ctrl+C',
  'Ctrl+V',
  'Ctrl+X',
  'Ctrl+A',
  'Ctrl+Z',
  'Ctrl+Y',
]);

const MODIFIER_KEYS = new Set(['Control', 'Shift', 'Alt', 'Meta', 'OS']);

const CODE_KEY_NAMES: Record<string, string> = {
  Enter: 'Enter',
  NumpadEnter: 'Enter',
  Backquote: '`',
  Comma: ',',
  Period: '.',
  Slash: '/',
  Semicolon: ';',
  Quote: "'",
  BracketLeft: '[',
  BracketRight: ']',
  Backslash: '\\',
  Minus: '-',
  Equal: '=',
  Space: 'Space',
  Backspace: 'Backspace',
  ArrowUp: 'ArrowUp',
  ArrowDown: 'ArrowDown',
  ArrowLeft: 'ArrowLeft',
  ArrowRight: 'ArrowRight',
};

const KEY_ALIASES: Record<string, string> = {
  ctrl: 'Ctrl',
  control: 'Ctrl',
  alt: 'Alt',
  option: 'Alt',
  shift: 'Shift',
  enter: 'Enter',
  return: 'Enter',
  space: 'Space',
  ' ': 'Space',
  backspace: 'Backspace',
  arrowup: 'ArrowUp',
  arrowdown: 'ArrowDown',
  arrowleft: 'ArrowLeft',
  arrowright: 'ArrowRight',
  backquote: '`',
  comma: ',',
  period: '.',
  slash: '/',
  semicolon: ';',
  quote: "'",
  bracketleft: '[',
  bracketright: ']',
  backslash: '\\',
  minus: '-',
  equal: '=',
  esc: 'Escape',
  escape: 'Escape',
};

type KeyEventLike = Pick<
  KeyboardEvent,
  'key' | 'code' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey' | 'repeat' | 'defaultPrevented'
> & {
  isComposing?: boolean;
  nativeEvent?: { isComposing?: boolean };
};

/** Maps a keyboard event's physical code (or fallback key name) to a canonical token. */
export function canonicalKeyFromEvent(
  event: Pick<KeyboardEvent, 'key' | 'code'>,
): string | undefined {
  const code = event.code || '';
  const match = /^(?:Key([A-Z])|Digit(\d)|(F\d{1,2}))$/u.exec(code);
  if (match) return match[1] ?? match[2] ?? match[3];
  const mappedCode = CODE_KEY_NAMES[code];
  if (mappedCode) return mappedCode;

  const key = event.key;
  if (!key || MODIFIER_KEYS.has(key)) return undefined;
  if (key.length === 1) {
    if (key === ' ') return 'Space';
    return /^[a-z]$/iu.test(key) ? key.toUpperCase() : key;
  }
  const fMatch = /^f(\d{1,2})$/iu.exec(key);
  if (fMatch) return `F${fMatch[1]}`;
  return KEY_ALIASES[key.toLowerCase()];
}

/** Builds a normalized accelerator string from a key event, or undefined for modifiers alone. */
export function shortcutFromEvent(
  event: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'altKey' | 'shiftKey'>,
): string | undefined {
  const key = canonicalKeyFromEvent(event);
  if (!key) return undefined;
  const parts: string[] = [];
  if (event.ctrlKey) parts.push('Ctrl');
  if (event.altKey) parts.push('Alt');
  if (event.shiftKey) parts.push('Shift');
  parts.push(key);
  return parts.join('+');
}

/** Canonicalizes a stored shortcut string; empty string denotes an explicitly unbound shortcut. */
export function normalizeShortcut(raw: string): string | undefined {
  const trimmed = raw.trim();
  if (trimmed === '') return '';
  let ctrl = false;
  let alt = false;
  let shift = false;
  let mainKey: string | undefined;

  // Handle trailing literal '+' (e.g. "Ctrl++") only if needed; standard keys split cleanly on '+'.
  for (const part of trimmed.split('+')) {
    const token = part.trim();
    if (!token) return undefined;
    const lower = token.toLowerCase();
    if (lower === 'ctrl' || lower === 'control') {
      ctrl = true;
    } else if (lower === 'alt' || lower === 'option') {
      alt = true;
    } else if (lower === 'shift') {
      shift = true;
    } else {
      if (mainKey !== undefined) return undefined;
      if (/^[a-z]$/iu.test(token)) mainKey = token.toUpperCase();
      else if (/^\d$/u.test(token)) mainKey = token;
      else if (/^f\d{1,2}$/iu.test(token)) mainKey = token.toUpperCase();
      else if (token.length === 1) mainKey = token;
      else mainKey = KEY_ALIASES[lower];
    }
  }
  if (!mainKey) return undefined;
  const parts: string[] = [];
  if (ctrl) parts.push('Ctrl');
  if (alt) parts.push('Alt');
  if (shift) parts.push('Shift');
  parts.push(mainKey);
  return parts.join('+');
}

/** Returns a Chinese error message when a binding is invalid or reserved, else undefined. */
export function validateShortcutBinding(binding: string): string | undefined {
  const normalized = normalizeShortcut(binding);
  if (normalized === undefined) return '无法识别这个快捷键组合，请重新按下。';
  if (normalized === '') return undefined;
  const hasPrimaryModifier =
    normalized.startsWith('Ctrl+') || normalized.startsWith('Alt+') || normalized.includes('+Alt+');
  if (!hasPrimaryModifier) {
    return '快捷键需要包含 Ctrl 或 Alt，避免影响正常打字或 Shift+Enter 换行。';
  }
  if (RESERVED_SHORTCUTS.has(normalized)) {
    return `${normalized} 是系统编辑快捷键，不能用于其他功能。`;
  }
  return undefined;
}

/** True when two shortcut scopes can be active at the same time. */
export function scopesOverlap(a: ShortcutScope, b: ShortcutScope): boolean {
  if (a === 'global' || b === 'global') return true;
  if (a === 'settings' || b === 'settings') return a === b;
  return true;
}

/** Checks whether a keyboard event matches a normalized shortcut string. */
export function matchesShortcut(
  event: KeyEventLike | ReactKeyboardEvent,
  binding: string | undefined,
): boolean {
  if (!binding) return false;
  const normalized = normalizeShortcut(binding);
  if (!normalized) return false;
  const isComposing =
    Boolean((event as KeyEventLike).isComposing) ||
    Boolean((event as KeyEventLike).nativeEvent?.isComposing);
  if (event.defaultPrevented || isComposing || event.repeat || event.metaKey) return false;

  const parts = normalized.split('+');
  const expectKey = parts.pop();
  const expectCtrl = parts.includes('Ctrl');
  const expectAlt = parts.includes('Alt');
  const expectShift = parts.includes('Shift');
  if (event.ctrlKey !== expectCtrl || event.altKey !== expectAlt || event.shiftKey !== expectShift)
    return false;
  return canonicalKeyFromEvent(event) === expectKey;
}

/** True while focus is inside a shortcut capture field so typing a combo records it instead of firing. */
export function isRecordingShortcutTarget(): boolean {
  const active = document.activeElement;
  return active instanceof HTMLElement && active.dataset.shortcutRecorder === 'true';
}
