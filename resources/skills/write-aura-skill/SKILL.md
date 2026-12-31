---
name: write-aura-skill
description: 和用户一起创建、编写或修复 Aura Skill（技能文件夹与 SKILL.md、references、scripts）。用户要新建技能、把重复流程沉淀成 Skill，或排查 Skill 读不到、格式报错、缺文件时用。
---

# 写 Aura Skill

Skill 是一个包含 `SKILL.md` 和可选参考文件、脚本的文件夹。它是给模型看的静态指引，不授予任何额外工具或权限。

## 你能做的和不能做的

- 能：在工作区或用户指定的目录里创建、修改、检查 Skill 文件夹和 `SKILL.md` 及附属文件。
- 不能：替用户导入、信任或启用 Skill。写好后告诉用户去 **设置 → Skill** 导入，或在工作区里点 **信任当前工作区的 Skill**。

## 放置位置

- 项目专用：`<工作区>/.agents/skills/<name>/SKILL.md`（或 `<工作区>/.claude/skills/<name>/SKILL.md`）。工作区里的 Skill 需要用户在 **设置 → Skill** 信任该工作区后才对模型生效。
- 全局共用 / 导入：写到工作区里一个独立文件夹，由用户在 **设置 → Skill → 导入文件夹** 导入 Aura（或自行放到 `%USERPROFILE%\.agents\skills\<name>\`）。
- 要把 Skill 和命令、Hook、MCP、面板等打包在一起时，请改用 `skills.load` 加载 `write-aura-plugin`。

## `SKILL.md` 格式要求

文件必须是 UTF-8，以 `---` 开头的 YAML front matter 开始，再用 `---` 结束，后面是非空的 Markdown 正文：

```markdown
---
name: release-check
description: 发布前核对版本号、测试与变更日志；用户要求发布检查时使用。
license: MIT
---

# 发布前核对

1. 检查版本号与变更日志。
2. 阅读 [清单](references/checklist.md) 并逐项确认。
```

字段约束：

- `name`（必填）：小写字母、数字和单个 `-`，不能以 `-` 开头或结尾，不能有 `--`，最长 64 字符，建议与文件夹名完全一致。
- `description`（必填）：最长 1024 字符，写清楚做什么、什么时候使用。
- `license`、`compatibility`（可选）：`compatibility` 最长 500 字符。
- `allowed-tools`（可选）：只作展示说明，Aura 不会因此自动允许或加载工具。
- YAML 只能用空格缩进，不能用 Tab；值里的特殊字符注意加引号；不支持的复杂结构会被拒读。

## 目录规模与链接规则

- 单个 `SKILL.md` 不超过 512 KB；整个文件夹最多 5000 个文件、512 MB、16 层目录。
- 工作区 Skill 文件夹内不要放符号链接或 Junction（挂载点）。
- 正文里的相对 Markdown 链接（如 `[清单](references/checklist.md)`）应指向包内真实存在的文件；代码span/代码块里的示例写法不会被当作缺文件。
- 单个通过文件工具读取的文本资源不超过 2 MB。

## 自检与交付

1. 确认 `<name>/SKILL.md` 为 UTF-8、开头和结尾都有 `---`、`name` 与文件夹名一致、`description` 非空、正文非空。
2. 检查正文里所有非代码块的相对链接 `[...](...)` 在文件夹里都真实存在，没有漏文件。
3. 确认文件夹内没有硬编码密钥、凭据或符号链接。
4. 告诉用户准确路径，以及下一步操作（在 **设置 → Skill** 中点击「信任当前工作区的 Skill」或「导入文件夹」）。
