# 发布流程

## 发布密钥

正式版的组件清单由两级证书签名：根证书只用来签发发布签名证书，根证书的公钥编进程序（`resources/release-trust/production/`）。

```powershell
node scripts/release/release-key.mjs init --backup <移动存储上的文件夹>
```

生成根证书与发布签名证书，私钥加密保存，口令由你输入；根证书的加密备份写到 `--backup`，本机不留根私钥。发布签名证书保存在 `%APPDATA%\Aura Release\signing`。

## 构建

```powershell
$env:RUSTFLAGS = "-C target-feature=+crt-static -C link-arg=/Brepro"
$env:AURA_PRODUCTION_RELEASE_BUILD = "1"
node scripts/cargo-release.mjs build --release --locked -p aura-core -p aura-launcher -p aura-sandbox-host -p aura-egress-proxy -p aura-elevated-helper -p aura-setup -p aura-chrome-host -p aura-desktop-control -p aura-memory-embedding-worker
corepack pnpm build
corepack pnpm --filter @aura/desktop package:dir
node scripts/release/build-release.mjs --version <x.y.z>
```

`AURA_PRODUCTION_RELEASE_BUILD=1` 把 `resources/release-trust/production/` 下的根证书编进检查签名的程序；正式版没有它时 `build-release.mjs` 直接拒绝。`build-release.mjs` 组装版本目录（桌面包、各程序、Chrome 扩展、固定版本的 PowerShell、许可证与第三方声明），签名组件清单（询问发布签名证书的口令），打出安装程序 `Aura-Setup-<版本>-x64.exe`、更新包 `Aura-Update-<版本>-x64.aura-update` 和 `SHA256SUMS`。组件清单里的构建提交取自运行 `build-release.mjs` 时的当前提交，所以从构建到签名之间不要提交。

Chrome 扩展放在版本目录的 `resources/chrome-extension`。`corepack pnpm build` 构建的是正式版扩展（`apps/chrome-extension/dist/production`）；组装时核对它的公钥、连接的主机名和版本号都属于这次发布，不符就拒绝并给出构建命令。扩展的版本号取自 `apps/chrome-extension/package.json`，随产品版本一起改。

更新由已安装版本的安装程序解析新版本的组件清单，它会拒绝不认识的组件种类。新组件沿用已发布版本认识、而这次发布没有用到的种类，不新增枚举值；`scripts/release/layout.test.mjs` 检查这一条。

测试时可以用 `--namespace test:<名字>`，安装到独立的位置，不影响正式安装。测试命名空间配对的是测试扩展，组装前先为它构建：

```powershell
$env:AURA_CHROME_TARGET = "test"; $env:AURA_CHROME_NAMESPACE = "aura.desktop.test.<名字>"
corepack pnpm --filter @aura/chrome-extension build
```

## 数据升级与回退

新版本第一次启动前，启动器问新版本的 Core 哪些数据库要先复制：`aura-core --store-migration-check <数据目录> --replacing <被替换的版本>`。数据库要迁移，或者被替换的版本读不了新版本写入的记录时，都要复制；回到上一个版本时恢复这份复制（回退对话框会说明更新之后的改动会丢失）。

旧版会拒绝或误读本版写入的记录时，须更新对应存储的 `RECORDS_READABLE_SINCE`。0.4.0 的执行库和模型库均为 `0.3.3`，0.4.1 和 0.4.2 均为 `0.4.1`。0.4.0 读不了压缩的模型请求记录，也拒绝记忆嵌入的传输记录。

0.4.3 将[执行库](../../crates/aura-persistence-v2/src/record_compatibility.rs)与[模型库](../../crates/aura-persistence/src/migration_check.rs)的最早可读版本均设为 `0.4.3`。同一用户消息可关联多次执行，0.4.2 会把每次续作都列成一条用户消息；模型提供商配置新增了每分钟上传上限（`upload_limit_mib_per_minute`），0.4.2 会拒绝包含该字段的模型设置记录。Core 同时检查磁盘上的实际结构。用 `--store-migration-check <数据根> --replacing 0.4.2` 核对已有且结构完整的两库时，应当备份执行库、模型库及其日志。可用[执行库与模型库的隔离测试](../../crates/aura-core/tests/core_tests/store_migration_check.rs)核对。

执行库要加表时，Core 在加表前先核对库的身份和结构。上次是正常退出的，整库检查留给就绪后的后台；不是正常退出的，先做整库检查再加表。整库检查随库变大，所有者规模（3.4 GB）的冷读量到过 35 秒，而 Main 最多等 Core 120 秒，超时会退回旧版本。

新版本第一次启动时，启动器调用 `aura-core --store-slim <数据目录> --first-start`。带这个参数时，除了清理旧内容，还会收回后台转换留下的空闲页；平时启动不带，不会因此弹出整理窗口。

以下为 0.2.0 时记录兼容性变化的例子。

- 执行数据库：批准范围里的电脑程序许可、请求选项里的速度、排队消息里的引用和桌面选择；
- `aura.db`：允许速度模式的模型设置。

发布前对照上一个发布提交，看 `scripts/architecture/contract-baseline.json` 的差异里有没有会存进数据库的类型。配置文件不经过这项复制，要看各模块自己的读法；例如界面设置，0.1.12 读到不认识的字段会照原样保留并忽略。

## 公开仓库

开发仓库与公开仓库分开。每次发布从要发布的提交导出公开源码：

```powershell
node scripts/release/export-public.mjs --out <新文件夹>
```

导出按 `scripts/release/public-tree.mjs` 选择文件，把 `public/` 下的文件放到对应位置，并检查：密钥（Aura 自己的扫描器）、本机路径与个人信息、超大文件、注释里的过程记录、指向未公开文件的引用、指向不存在文件的导入。任何一项不通过就不导出。加 `--build` 会再把导出的目录当作新仓库安装、编译、跑检查和单元测试；发布时不在本机跑它（一次约 11 分钟，另占 11 GB），改由公开仓库的 CI 在 GitHub 的机器上做同样的检查（所有者 2026-10-31 决定）。

## 发布

1. 推送公开仓库前整跑一次 `cargo xtask check-all`，在改版本号之前跑，复用开发时的编译缓存（所有者 2026-12-06 决定，取代 2026-10-31 的“发布前不整跑”）。其中写真实 Windows 凭据管理器或注册表的端到端用例要先经所有者同意；没有同意就用 `--skip-e2e` 整跑，再单独跑其余端到端用例，没跑的写进发布记录。改版本号会让每个 crate 重新编译，所以改版本号之后，构建提交上只跑它会影响的检查：`cargo xtask contracts --check`、`cargo xtask validate-manifests`、`corepack pnpm format:check`（也查更新记录）、`corepack pnpm manifests:check`、`node --test "scripts/release/*.test.mjs"`。没在构建提交上跑的测试写进发布记录。再从要构建的提交导出一次公开源码（不带 `--build`，约半分钟）。导出检查不通过时在构建前改好，公开的源码才能就是构建提交。
2. 构建并安装测试，确认更新、回退、卸载正常。组装会从 Visual Studio 的 x64 VC143 可再发行目录取文件版本至少为 14.44 的四个 CRT DLL，并在签名组件清单里记录路径和哈希。发版前人工对照 Hugging Face 的 [meta.json](https://huggingface.co/.well-known/meta.json) 核对本地模型清单里的下载主机，按全名包含 `cdnDomains` 和下载用的 `lfsDomains`。
3. 导出公开源码，作为一次提交推送到公开仓库，打上版本标签。推送后看公开 CI 的结果；不通过时改好，经所有者同意再推一个后续提交，标签不动。
4. 在 GitHub 建 Release，上传安装程序、更新包和 `SHA256SUMS`；说明取自 `CHANGELOG.md` 里这个版本的一节，包括已知限制。

应用内的更新检查读取公开仓库的 Releases，找名为 `Aura-Update-<版本>-x64.aura-update` 的资产。

<details>
<summary>过时表述（保留原文）</summary>

> 存储的记录默认拒绝未知字段和取值。所以一个版本开始存上一版会拒绝的字段或枚举值时，要把对应数据库的 `RECORDS_READABLE_SINCE` 改成这个版本号：执行数据库在 `crates/aura-persistence-v2/src/record_compatibility.rs`，存模型设置的 `aura.db` 在 `crates/aura-persistence/src/migration_check.rs`。0.1.8 起执行数据库是 `0.1.8`，因为粗估的 token 计数标为 `approximate`，0.1.7 读不了。0.2.0 起两个都是 `0.2.0`，0.1.12 读不了以下记录：

</details>
