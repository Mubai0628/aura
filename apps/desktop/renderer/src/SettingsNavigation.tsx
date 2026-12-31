import { Fragment, useLayoutEffect, useRef, useState } from 'react';
import { AppIcon, type IconName } from './app-icons';
import type { SettingsSection } from './app-shell-types';
import { UpdateDot } from './app-updates/UpdateDot';
import './settings-navigation.css';

// Group titles are labels, not pages. Keywords match a page's controls as well as its name.
const GROUPS: readonly (readonly [
  group: string,
  pages: readonly {
    icon: IconName;
    label: string;
    value: SettingsSection;
    keywords?: readonly string[];
  }[],
])[] = [
  [
    '基础',
    [
      {
        icon: 'settings',
        label: '通用',
        value: 'general',
        keywords: [
          ...['外观', '主题', '动画', '高帧', '独显', '权限', '沙箱', '隔离', '兼容环境'],
          ...['语音输入', '语音识别', '转写', '麦克风', 'SenseVoice', 'DeepSeek', '口语', '听写'],
          ...['环境', 'git', 'powershell', 'cmd', '终端', '调试'],
          ...['通知', '提醒', '审批', '完成'],
        ],
      },
      {
        icon: 'model',
        label: '模型',
        value: 'models',
        keywords: ['提供商', '连接', '代理', 'api key'],
      },
      { icon: 'wrench', label: '工具', value: 'tools' },
      {
        icon: 'desktop',
        label: '高级功能',
        value: 'advanced',
        keywords: [
          ...['网络', '浏览器', '网站', '阻止', '调试', 'chrome'],
          ...['电脑操控', '程序', '截图', '鼠标', '键盘', '总是允许', '操控方式', '前台', '小窗'],
          ...['快捷键', '剪贴板'],
        ],
      },
      {
        icon: 'key',
        label: '快捷键',
        value: 'shortcuts',
        keywords: [
          '热键',
          '按键',
          '组合键',
          '追加发送',
          'Ctrl+Enter',
          '新建会话',
          '停止',
          '侧边栏',
          '工具栏',
          '模型',
          '语音',
          '终端',
          '审查',
          '文件',
          '浏览器',
          '进程',
          '多 Agent',
          '电脑操控',
        ],
      },
    ],
  ],
  [
    '智能能力',
    [
      { icon: 'file', label: '个人指令', value: 'personal-instructions' },
      { icon: 'bookmark', label: '记忆', value: 'memory' },
      { icon: 'slash', label: '命令', value: 'commands' },
      {
        icon: 'agents',
        label: '多 Agent',
        value: 'agents',
        keywords: ['子 Agent', 'token', '预算', '用时', 'CPU'],
      },
    ],
  ],
  [
    '扩展',
    [
      { icon: 'puzzle', label: '插件', value: 'plugins' },
      { icon: 'book', label: 'Skill', value: 'skills' },
      { icon: 'plug', label: 'MCP', value: 'mcp' },
      { icon: 'activity', label: 'Hook', value: 'hooks' },
    ],
  ],
  [
    '系统',
    [
      {
        icon: 'archive',
        label: '归档',
        value: 'archive',
        keywords: ['删除', '恢复', '会话', '工作区'],
      },
      {
        icon: 'folder',
        label: '存储',
        value: 'storage',
        keywords: ['数据', '位置', '移动', '磁盘', '安装', '文件夹'],
      },
      {
        icon: 'refresh',
        label: '关于与更新',
        value: 'about',
        keywords: ['版本', '更新', '下载', '回退', '关于'],
      },
    ],
  ],
];

const plain = (words: string) => words.trim().toLocaleLowerCase('zh-CN');

/** The settings pages whose name or controls the search finds; one slab slides to the open one. */
export function SettingsNavigation({
  query,
  section,
  onChange,
}: {
  query: string;
  section: SettingsSection;
  onChange: (section: SettingsSection) => void;
}) {
  const wanted = plain(query);
  const groups = GROUPS.map(
    ([group, pages]) =>
      [
        group,
        pages.filter((page) =>
          [page.label, ...(page.keywords ?? [])].some((word) => plain(word).includes(wanted)),
        ),
      ] as const,
  ).filter(([, pages]) => pages.length > 0);
  const nav = useRef<HTMLElement>(null);
  const [mark, setMark] = useState<number>();
  useLayoutEffect(() => {
    setMark(nav.current?.querySelector<HTMLElement>('[aria-current="page"]')?.offsetTop);
  }, [section, wanted]);
  return (
    <nav aria-label="设置分类" className="settings-navigation" ref={nav}>
      {mark === undefined ? null : (
        <span
          aria-hidden="true"
          className="settings-navigation-mark"
          style={{ transform: `translateY(${mark}px)` }}
        />
      )}
      {groups.map(([group, pages]) => (
        <Fragment key={group}>
          <p>{group}</p>
          {pages.map((page) => (
            <button
              aria-current={section === page.value ? 'page' : undefined}
              key={page.value}
              type="button"
              onClick={() => onChange(page.value)}
            >
              <AppIcon name={page.icon} />
              <span>{page.label}</span>
              {page.value === 'about' ? <UpdateDot /> : null}
            </button>
          ))}
        </Fragment>
      ))}
      {groups.length === 0 ? <p>没有匹配的设置</p> : null}
    </nav>
  );
}
