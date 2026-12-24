# 发布报告：隐藏即锁、开机自启、双安装包与体积/性能优化

- 版本：0.1.0（Windows 10/11 x64，Tauri 2 + React 19 + WebView2）
- 基线：`03af7c4`（上一轮 release 产物：`password-vault.exe` 5,840,896 B、在线安装包 2,004,690 B）
- 本轮代码签名未接入（无证书），已在「签名待办」中列出所需材料与接入点
- 验证数据均在独立临时库 `%TEMP%\perf-1000.vault`（1000 条条目、Argon2id 64 MiB / t=3 / p=4）上采集，未触碰真实库 `H:\password\密码库.vault`
- 第二轮验收修复（自启目标写错、扫描定位、自定义符号）见第 5 章；三项修复均在重新打包的在线安装包上实测

---

## 1. 本轮改动清单

### 1.1 隐藏到托盘即锁定

| 位置 | 改动 |
| --- | --- |
| `src-tauri/src/vault/appconfig.rs` | 新增应用级设置 `lock_on_hide`（默认 `true`），`app-settings.json` 落盘；提供 `lock_on_hide(app)` / `set_lock_on_hide(app, value)` |
| `src-tauri/src/commands.rs` | 新增命令 `set_lock_on_hide` |
| `src-tauri/src/lib.rs` | 关窗事件：`minimize_to_tray` 时隐藏窗口，若 `lock_on_hide` 为真则调用 `session::lock(app, "tray_hide")`（复用现有锁定流程：epoch+1、广播 `vault:locked`、清剪贴板、drop 清零密钥）；为假时仅隐藏，自动锁定仍然生效 |
| `src/lib/vault.ts` | `LOCK_REASON_TEXT.tray_hide = "隐藏到托盘，已锁定"`；`AppSettings.lock_on_hide`；`setLockOnHide()` |
| `src/App.tsx` | 设置弹窗新增「隐藏到托盘时立即锁定（推荐）」，关闭托盘常驻时该开关禁用 |

### 1.2 开机自启（应用内开关 + 安装勾选）

| 位置 | 改动 |
| --- | --- |
| `src-tauri/src/vault/autostart.rs`（新增） | 自实现 Windows 自启：直接读写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名「密码库」，内容为**安装目录主程序**的带引号绝对路径；同时写 `StartupApproved\Run` 启用标记；写入后回读校验；启动时 `reconcile()` 校正历史遗留的错误值 |
| `src-tauri/Cargo.toml` | 移除 `tauri-plugin-autostart`（其 `enable()` 固定用 `current_exe()`、`is_enabled()` 只看值是否存在），改为 `[target.'cfg(windows)'.dependencies] windows-registry = "0.6"`（与 lock 中已有版本一致） |
| `src-tauri/src/lib.rs` | 去掉插件注册；`apply_install_autostart()` 改为调用 `autostart::apply_install_option()`（有安装标记则开启，否则校正） |
| `src-tauri/src/commands.rs` | `autostart_enabled` / `set_autostart` 走新模块：状态 = 注册表值指向的主程序 == 本机安装目录主程序，且未被任务管理器禁用 |
| `src-tauri/nsis/hooks.nsh` | `NSIS_HOOK_PREFINISHPAGE`：安装「启动选项」页（默认不勾），勾选只写标记文件 `autostart-on-first-run`；`NSIS_HOOK_POSTINSTALL`（新增）：把 `$INSTDIR` 写入 `%APPDATA%\com.password.vault\install-dir`，作为自启目标的唯一权威来源，**安装包自身从不写 Run**；`NSIS_HOOK_POSTUNINSTALL`：清理 Run/StartupApproved「密码库」「password-vault」与两个标记 |
| `src-tauri/tauri.conf.json` | `bundle.windows.nsis.installerHooks = "nsis/hooks.nsh"` |
| `src/App.tsx`、`src/lib/vault.ts` | 设置弹窗新增「开机自动启动（仅当前用户）」，文案注明目标固定为安装后的主程序、状态以注册表为准 |

### 1.3 双安装包

- 在线小包：默认 `bundle.windows.webviewInstallMode = downloadBootstrapper`，安装时按需下载 WebView2。
- 离线完整包：新增 `src-tauri/tauri.offline.conf.json`（`webviewInstallMode = offlineInstaller`，内嵌 WebView2 常青离线安装器），构建时用 `--config` 覆盖，不改主配置。

```bash
# 在线包
npm run tauri build
# 离线包
npm run tauri build -- --config h:/development/Work_tree/2026/password/src-tauri/tauri.offline.conf.json
```

### 1.4 体积与性能优化

Rust（`src-tauri/Cargo.toml` → `[profile.release]`）

```toml
codegen-units = 1
lto = "fat"
opt-level = "z"
panic = "abort"
strip = true
```

- 依赖核查结论：`hkdf`、`sha2`、`getrandom`、`thiserror` 均在用，无可删除的未使用依赖；插件与 Tauri 默认特性未见可安全裁剪项，本轮未做 feature 精简（避免影响既有功能）。
- `panic = "abort"` 与现有错误处理兼容：业务错误全部走 `Result`/`VaultError`，无 `catch_unwind` 依赖；构建与端到端运行均正常。

前端

| 位置 | 改动 |
| --- | --- |
| `src/App.tsx` | `PasswordGenerator`、`VaultScanner` 改为 `React.lazy` + `Suspense`，非首屏页签不再进首包 |
| `vite.config.ts` | `target: esnext`、`minify: true`（Vite 8 使用 oxc 压缩）、`cssMinify`、`sourcemap: false`、`assetsInlineLimit: 4096` |
| `src/components/EntryManager.tsx` | ① 搜索输入 150 ms 防抖；② 标签集合只在增删改时拉取（打字不再重复 `all_tags`）；③ 行级 `memo`（`GroupHead`/`EntryRow`）+ 全部回调 `useCallback`；④ 行数 >120 时启用窗口化虚拟列表（仅渲染视口 ±4 行） |
| `src/App.css` | 虚拟列表样式（`--virtual` / `.vgroups` / `.vrow`），行高常量按实测校准：分组头 46 px、普通条目 106 px、带 TOTP 条目 126 px |

产物对比（`dist/`）

| 资源 | 体积 | gzip |
| --- | --- | --- |
| `index-*.js`（首屏） | 278.30 kB | 84.72 kB |
| `PasswordGenerator-*.js`（按需） | 3.36 kB | 1.57 kB |
| `VaultScanner-*.js`（按需） | 4.98 kB | 2.16 kB |
| `index-*.css` | 27.39 kB | 5.86 kB |

---

## 2. 体积与性能前后对比

### 2.1 测量口径

- 基线二进制：`03af7c4` 的 release 产物（`%TEMP%\vault-baseline\password-vault.exe`）。
- 优化后二进制：本轮构建（`%TEMP%\vault-after\password-vault.exe`）。
- 同一台机器、同一份 1000 条夹具库、同一套 CDP 脚本（WebSocket 直连 `http://tauri.localhost/` 页面执行 `Runtime.evaluate`）。
- 冷启动、解锁各跑 5 次取中位数；内存取「主进程 + 该应用全部 WebView2 子进程」的工作集之和（6 个进程，其中主进程单独列出）。
- 解锁口径：从提交表单到**列表出现第一条条目**（`.account` 数量 > 0）。
- 搜索口径：① 后端 `search_entries` 单次 IPC；② 单字符输入到列表 DOM 首次变更；③ 连续输入 8 个字符期间列表 DOM 变更批次。

### 2.2 体积

| 指标 | 优化前 | 优化后 | 变化 |
| --- | --- | --- | --- |
| `password-vault.exe` | 5,840,896 B (5.57 MiB) | 3,803,648 B (3.63 MiB) | **-34.9%** |
| 在线安装包（NSIS） | 2,004,690 B (1.91 MiB) | 1,542,110 B (1.47 MiB) | **-23.1%** |
| 离线安装包（内嵌 WebView2） | 未构建 | 300,634,619 B (286.71 MiB) | 新增 |
| 安装后占用（程序目录） | 3.7 MB | 3.7 MB | 持平 |

### 2.3 性能

| 指标 | 优化前 | 优化后 | 变化 |
| --- | --- | --- | --- |
| 冷启动到可交互（出现解锁表单） | 596 ms（549–691） | 563 ms（547–688） | -5.5% |
| 解锁到列表可见（1000 条） | 847 ms（806–881） | **185 ms**（166–190） | **-78.2%** |
| 常驻内存·全进程树（已解锁、1000 条） | 858 MB | **517 MB** | **-39.7%** |
| 常驻内存·主进程 | 31.9 MB | 31.6 MB | 基本持平 |
| 解锁期间峰值内存 | 1,036 MB | 539 MB | -48.0% |
| 列表 DOM 节点数（1000 条） | 49,000 | **251** | **-99.5%** |
| 后端 `search_entries` IPC | 4–5 ms | 5–6 ms | 持平（1 ms 级噪声） |
| 单字符输入 → 列表更新 | 133 ms（120/133/299） | 159 ms（157/159/161） | +26 ms（防抖代价） |
| 连续输入 8 字符的列表更新批次 | 3 次 | **1 次** | -67% |
| 滚动帧率（1000 条，滚动 2.2 s） | 65 fps | 64 fps | 持平（受刷新率上限） |

结论与说明：

- **解锁耗时**的收益来自「不再一次性创建 1000 条 × 约 49 个 DOM 节点」：基线 5 次样本稳定在 806–881 ms，优化后稳定在 166–190 ms（其中后端 Argon2id 约 85 ms，其余为解密、解码与首屏渲染）。
- **内存**收益同样来自 DOM 数量 49,000 → 251；主进程内存基本不变，说明节省的是 WebView2 渲染进程/合成进程开销。
- **单字符搜索延迟从 133 ms 变为 159 ms**，是 150 ms 防抖的直接代价；换来的是连续输入时列表更新批次 3 → 1、后端调用次数同步下降（不再每个字符都查库并重渲染）。这是本轮明确的取舍，不做数字粉饰。
- **滚动帧率**两侧都接近显示器刷新率上限（约 65 fps），说明在 1000 条规模下滚动本来就不是瓶颈，虚拟列表的收益体现在内存与首屏渲染，而不是帧率。

### 2.4 已到瓶颈 / 不适用的优化

| 项 | 结论 |
| --- | --- |
| 静态资源预压缩（gzip/brotli） | 不适用：Tauri 从内嵌资源通过自定义协议读取，不经 HTTP 传输层压缩；资源本身已在二进制内压缩，再预压缩只增加体积 |
| 滚动帧率 | 已到瓶颈：两侧均为显示器刷新率上限（约 65 fps），继续优化无收益 |
| 后端 `search_entries` | 已到瓶颈：1000 条全量过滤 4–6 ms，属 IPC 往返与序列化开销，继续优化收益低于风险 |
| Argon2id 参数 | 明确不降：仍为 64 MiB / t=3 / p=4，不能为体积或解锁数字牺牲加密强度 |
| 进一步裁剪 Rust 依赖/特性 | 本轮未做：现有依赖均在用，裁剪默认特性易影响 WebView2/托盘等既有能力，风险大于收益 |

---

## 3. 双安装包说明

| | 在线小包 | 离线完整包 |
| --- | --- | --- |
| 配置 | 默认 `downloadBootstrapper` | `src-tauri/tauri.offline.conf.json`（`offlineInstaller`，`silent: true`） |
| 体积 | 1,542,110 B (1.47 MiB) | 300,634,619 B (286.71 MiB) |
| WebView2 | 安装时按需下载（需要联网） | 内嵌常青离线安装器，无需联网 |
| 适用场景 | 绝大多数联网环境、日常分发、体积敏感 | 内网/离线机器、交付给终端用户的一次性安装 |
| 实测（静默 `/S`） | 安装 <1 s（本机已装 WebView2），安装后 3.7 MB | 安装 17 s（含 WebView2 离线安装器检查/安装），安装后 3.7 MB |

两个包均实测通过：静默安装 → 启动 → 解锁 1000 条库 → 虚拟列表渲染（DOM 251 节点）→ 设置页三个开关状态正确 → 静默卸载。卸载后：安装目录删除、`HKCU\...\Run\密码库` 与 `StartupApproved\Run\密码库` 清空，用户数据（`%APPDATA%\com.password.vault`）与库文件保留。

构建产物路径（构建目录，不随仓库提交）：

- `src-tauri/target/release/password-vault.exe`
- `src-tauri/target/release/bundle/nsis/密码库_0.1.0_x64-setup.exe`（最后一次构建是哪个包取决于是否带 `--config`）

---

## 4. 功能验证证据

### 4.1 隐藏到托盘即锁定（`lock_on_hide = true`，默认）

```
解锁成功                       state=unlocked, epoch=1
WM_CLOSE（关窗）→ 进程存活     窗口可见=false
关窗后状态                     state=locked, epoch=2（密钥已清零、剪贴板已清）
重新显示窗口                   提示条文本「隐藏到托盘，已锁定」，页面回到解锁表单
```

### 4.2 关闭「隐藏即锁」（`lock_on_hide = false`）

```
设置 set_lock_on_hide(false)  →  {minimize_to_tray: true, lock_on_hide: false}
解锁后关窗                    进程存活=true，窗口可见=false
状态                          state=unlocked, epoch=1（按预期不锁定，仍受自动锁定约束）
```

### 4.3 开机自启与注册表一致性

> 本节是第一轮的原始验证记录；第二轮修复后（改用 `vault/autostart.rs` 显式写入安装目录主程序）的实际注册表值、自愈与卸载证据见 **5.1**。

自启项实际写在 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名是**产品名「密码库」**；同时写入 `Explorer\StartupApproved\Run\密码库`（任务管理器可见且为启用状态）。

```
初始            autostart_enabled=false，注册表无该值
开启            → true，注册表值 = "…\password-vault.exe"
关闭            → false，注册表值被删除（界面状态 == 注册表实际状态）
安装勾选路径    写入标记文件 → 首启动后注册表值出现、标记文件被删除、界面 autostart_enabled=true
                → 界面关闭后注册表值删除
交互式安装     页面顺序：欢迎使用 → 选择安装位置 → 启动选项 → 正在安装 → 完成
                「启动选项」页出现，勾选后安装完成，应用被拉起，注册表自启项已写入
卸载            安装目录删除；Run 值与 StartupApproved 值均被清理；用户数据保留
```

> 说明：静默安装（`/S`）不会显示自定义页，因此不会写标记、默认不开自启；交互式安装默认不勾选（脚本内 `NSD_SetState ${BST_UNCHECKED}`）。

---

## 5. 第二轮验收问题修复

### 5.1 开机自启写错目标

**根因**

1. `tauri-plugin-autostart` 在插件 setup 时把 `current_exe()` 固定成自启目标（`tauri-plugin-autostart-2.7.0/src/lib.rs:233-237`）。只要这一次运行的不是安装目录里的主程序，写进注册表的就永久是那个路径。上一轮验证时应用是从打包输出目录启动的，机器上实测到的遗留值就是

   ```
   HKCU\...\Run\密码库 = "H:\development\Work_tree\2026\password\release\密码库\password-vault.exe"
   ```

   指向构建产物目录而不是安装后的程序。
2. 同一个 crate 的 `is_enabled()` 只判断「值存在」（`auto-launch-0.6.1/src/windows.rs:156-168`），不校验目标是否为本机安装目录里的主程序、是否还存在、是不是安装器。于是设置开关显示「已开启」，指向错误的可执行文件也不会被发现，更不会自动纠正。
3. 应用本身没有「安装路径」这一权威来源，无法区分「正在运行的 exe」和「安装后的主程序」。

**修复**

- 新增 `src-tauri/src/vault/autostart.rs`，彻底绕开插件：自启目标按 `install-dir` 标记（NSIS `POSTINSTALL` 写入 `$INSTDIR`）→ `%LOCALAPPDATA%\密码库` 内的主程序 → 当前进程 exe 的顺序解析；文件名含 `setup/install/uninstall/安装/卸载` 的一律拒绝，`enable()` 里再校验一次。
- 写入后**回读校验**，值不一致直接报错；`is_enabled()` 改为「注册表值解析出的路径 == 解析出的安装主程序，且文件存在、非安装器、未被任务管理器禁用」。
- 启动时 `reconcile()`：值存在但指向安装器/失效文件/其它副本时重写为安装主程序；无法确定安装路径时清除该值；同时清理历史写进 HKLM 的残留。
- `NSIS_HOOK_POSTINSTALL` 只写安装目录标记，安装包自身从不写 Run；卸载钩子清理两个值名与两个标记。

**实测证据**（在线安装包 `密码库_0.1.0_x64-setup.exe`，静默 `/S`）

```
安装后 install-dir 标记 = C:\Users\Max_Ji\AppData\Local\密码库
安装后 HKCU\...\Run\密码库 = （不存在）            ← 安装包不注册自启项
写首启动标记（等价勾选「开机自动启动」）→ 启动应用
首启动后 Run 值 = "C:\Users\Max_Ji\AppData\Local\密码库\password-vault.exe"
  路径存在 = True；不含 setup/installer 字样；StartupApproved\Run\密码库 = 02 00 00 00 00 00 00 00 00 00 00 00
  标记文件已被消费（autostart-on-first-run 删除）
直接执行该 Run 值 → 进程路径 = C:\Users\Max_Ji\AppData\Local\密码库\password-vault.exe
设置开关 set_autostart(false) → 返回 false；Run 与 StartupApproved 值均被删除
设置开关 set_autostart(true)  → 返回 true；注册表值 = 安装目录主程序（开关与注册表逐字一致）
注入坏值（把 Run 改成 …\密码库_0.1.0_x64-setup.exe）→ 重启应用后自动校正：
  [autostart] 发现无效自启项："…\密码库_0.1.0_x64-setup.exe"
  [autostart] HKCU\...\Run "密码库" = "C:\Users\Max_Ji\AppData\Local\密码库\password-vault.exe"
  [autostart] 已校正为安装目录里的主程序
从 %TEMP%\pv-fake\password-vault.exe 启动（模拟「从安装包目录运行」）→ set_autostart(true) 后
  Run 仍为 "C:\Users\Max_Ji\AppData\Local\密码库\password-vault.exe"（不再被运行位置劫持）
卸载 → 安装目录删除；Run / StartupApproved 值清空；install-dir 与 autostart 标记删除；用户数据保留
```

单元测试：`vault::autostart::tests`（安装器名拒绝、带引号/裸路径解析、路径比较）3 项全部通过。

### 5.2 本机扫描定位不准

**根因**

1. `reveal_in_explorer` 用 `Command::arg("/select,<path>")`，路径含空格时 Rust 会再包一层引号（`"/select,C:\a b\x.vault"`），explorer 解析失败，只打开默认目录，用户「找不到对应 .vault」；同时缺少对完整路径的复制入口。
2. 命中文件没有存在性校验：扫描到 `%TEMP%` 里的副本后即使已被清理，结果仍显示为有效文件。
3. 跳过的目录原来直接 `continue`，既不在结果里也不写日志；`SKIP_DIRS` 与实际目录名**大小写敏感**比较，`$Recycle.Bin`、`System Volume Information` 实际上会被当成普通目录扫描。

**修复**

- 定位：改为原始命令行 `/select,"<完整路径>"`（`std::os::windows::process::CommandExt::raw_arg`），并新增 `select_arg()` 单元测试锁定带空格/中文路径的引号形式；每条结果新增「复制路径」按钮（完整路径不截断，`title` 也是完整路径）。
- 失效标注：`ScanHit.exists` 在扫描结束时回查文件；`ScanHit.transient` 标记 `%TEMP%`、`%WINDIR%\Temp`、回收站内的命中；UI 显示「文件已不存在」/「临时目录，可能被清理」；点击「打开所在文件夹」若文件已消失，Rust 返回「文件已不存在」，界面同步打标并提示。
- 覆盖记录：新增 `ScanDone.roots`（每个根目录：已扫描 / 目录不存在 / 无法读取）与 `ScanDone.skipped` / `skipped_total`（无权限、回收站、系统目录、构建缓存、超深目录，各自带原因），结果里可展开「扫描覆盖情况」，同时 `eprintln!` 写日志；`SKIP_DIRS` 改为大小写不敏感比较，回收站不再被扫描。
- 相对路径的根目录先补成绝对路径，保证结果里是可复制的完整路径。

**实测证据**（真实窗口 + 构造夹具，路径含空格与中文）

```
扫描完成：检查 2 个文件，命中 2 个密码库，耗时 0.01 秒，跳过 2 个目录
命中 1: H:\development\Work_tree\2026\password\tmp-scan\工作 副本.vault
命中 2: C:\Users\Max_Ji\AppData\Local\Temp\扫描 测试\子 目录\密码 库.vault  [临时目录，可能被清理]
扫描覆盖情况：
  H:\development\Work_tree\2026\password\tmp-scan                     已扫描
  C:\Users\Max_Ji\AppData\Local\Temp\扫描 测试                        已扫描
  H:\不存在的 目录                                                    目录不存在
  H:\development\Work_tree\2026\password\tmp-scan\$Recycle.Bin        回收站，默认跳过
  C:\Users\Max_Ji\AppData\Local\Temp\扫描 测试\无权限目录              无法读取（拒绝访问。 (os error 5)）
点击「打开所在文件夹」→ explorer 实际选中项 = H:\...\tmp-scan\工作 副本.vault（Shell.Application FocusedItem.Path）
点击「复制路径」→ 剪贴板 = H:\development\Work_tree\2026\password\tmp-scan\工作 副本.vault
删除命中文件后再点「打开所在文件夹」→ 提示「文件已不存在」，该行打上「文件已不存在」标记
```

单元测试：`vault::scan::tests`（`/select,"…"` 形式、回收站原因、大小写不敏感跳过）3 项全部通过。

### 5.3 随机密码符号可自定义

**根因**：符号集是 `src/lib/password.ts` 里写死的常量 `SYMBOLS`，界面只有复选框，持久化结构 `GeneratorConfig` 也没有符号内容，用户无法改成自己需要的符号。

**修复**

- `password.ts`：导出 `DEFAULT_SYMBOLS`；新增 `normalizeSymbols()`（去空白、去重、保持顺序）与 `checkCharOptions()`（至少一类字符；勾选符号但符号集为空时返回明确错误）；`generatePassword(length, options, symbols)` / `getPoolSize(options, symbols)` 支持自定义符号集。
- `generatorSettings.ts`：`GeneratorConfig.symbolChars` 随 `length`/`options` 一起写入 `localStorage`（`vault.generator`），旧配置缺字段时回落到默认符号集。
- `PasswordGenerator.tsx`：符号集改为可编辑输入框（默认预填常用符号、显示去重后字符数），失焦自动去重并提示；勾选「符号」且输入为空时不生成密码，直接提示；未勾选符号时输入框禁用但保留内容。
- `EntryManager.tsx`：条目编辑弹窗的「生成」读取同一份配置（含 `symbolChars`），参数不可用时给出明确错误而不是生成缺符号位的密码。

**实测证据**（真实窗口）

```
输入「@# @#!*」→ 失焦后 value=@#!*，提示「已自动去除空白与重复符号」，localStorage.symbolChars=@#!*
勾选符号但清空输入 → 结果区提示「已勾选符号但符号集为空：请填写符号，或取消勾选「符号」」，复制/重新生成按钮均禁用
符号集 = @#!* → 生成密码 qc@keLvDLV0!xgdW，其中非字母数字字符 = @、!（均为自定义集合内字符）
完全退出应用再启动 → 输入框仍为 @#!*、符号仍勾选，生成密码 67umLrF9cEk#4Kbf
条目编辑弹窗点「生成」→ Ary#Jj7BzY9Q5eUq（# 属于自定义集合，与随机密码页同一份参数）
```

### 5.4 构建与产物

```
npm run build   → tsc 无错误；dist：index-*.js 279,035 B / index-*.css 28,595 B /
                  PasswordGenerator-*.js 4,325 B / VaultScanner-*.js 6,571 B
cargo check     → 通过（0 warning 新增）
cargo check --all-targets → 通过，无新增 warning
cargo test --lib → 13 passed, 1 ignored（新增 autostart 3 项、scan 3 项）
npx tauri build → release 编译 1m32s
```

| 产物 | 体积 | 说明 |
| --- | --- | --- |
| `src-tauri/target/release/password-vault.exe` | 3,796,992 B（3.62 MiB） | 移除 `tauri-plugin-autostart` 后比上一轮 3,803,648 B 再小 6,656 B |
| `src-tauri/target/release/bundle/nsis/密码库_0.1.0_x64-setup.exe` | 1,543,458 B（1.47 MiB） | 本轮只重打在线包；离线包未重出，仍为 300,634,619 B |

安装/卸载实测均在默认目录 `%LOCALAPPDATA%\密码库` 完成，用户配置只被 `create_vault` 写过的 `last-vault.json` 已从备份还原并核对哈希（`7936DF18859419F4F2CDA94085B26333A3EAF806CB596DA1383546AB169F01C9`），临时库/夹具/脚手架全部删除。

---

## 6. 代码签名待办

本轮未做签名（无证书）。接入所需材料与步骤：

1. 需要用户提供：
   - 代码签名证书：OV/EV，`.pfx` + 密码，或云签名/Hardware Token（如 DigiCert KeyLocker、Azure Trusted Signing）；
   - 证书主体名称与期望的时间戳服务（如 `http://timestamp.digicert.com`）。
2. Tauri 配置接入点（`src-tauri/tauri.conf.json` → `bundle.windows`）：

   ```json
   {
     "certificateThumbprint": "<证书指纹>",
     "digestAlgorithm": "sha256",
     "timestampUrl": "http://timestamp.digicert.com"
   }
   ```

   证书装在当前用户证书库时用 `certificateThumbprint`；使用 PFX 时应改为在构建后用 `signtool sign /f cert.pfx /p <密码> /fd sha256 /tr <时间戳> /td sha256` 对 `password-vault.exe` 与安装包签名，并用 `!uninstfinalize` 处理卸载程序。
3. 需一并签名的对象：`password-vault.exe`、`密码库_0.1.0_x64-setup.exe`、安装包内的 `uninstall.exe`。
4. 签名后需要复测：SmartScreen 提示、安装/卸载流程、`/S` 静默安装（签名不影响行为，但需要回归一次）。

---

## 7. 遗留风险

| 风险 | 说明 / 缓解 |
| --- | --- |
| 安装目录被手工移动 | 自启目标优先取 `%APPDATA%\com.password.vault\install-dir` 标记；若该路径已失效，回落到 `%LOCALAPPDATA%\密码库` 与当前进程 exe，并把旧值重写（日志可见）。便携运行（未安装）时会注册当前进程路径 |
| 任务管理器里手工禁用自启 | `is_enabled()` 读 `StartupApproved\Run`，被禁用时开关会如实显示为关闭；重新打开开关会重写启用标记 |
| 扫描不递归回收站/系统目录 | `$Recycle.Bin`、`System Volume Information`、`Windows` 等默认跳过，但会作为「跳过目录 + 原因」出现在结果里；要扫描回收站需用其他工具 |
| `exists` 只在扫描结束时回查 | 扫描完成后才被删除的文件不会自动打标，需要重新扫描或点一次「打开所在文件夹」触发校验 |
| 无权限目录只记录不下钻 | 拒绝访问的目录会出现在「扫描覆盖情况」里，但内容不可见；如需完整结果要以更高权限运行 |
| 自定义符号去空白 | 空白字符会被去掉（避免不可见符号导致误判），需要空格请改用其它符号；每个字符独立生效，不支持多字符组合 |
| 虚拟列表行高为常量 | 分组头 46 px / 条目 106 px / 带 TOTP 126 px 是按当前样式实测校准；若后续改条目样式（新增行、字号）需同步更新常量，否则会出现行间空白或裁切 |
| 行数 ≤120 时不启用虚拟列表 | 保持原有渲染路径，避免小列表出现定位抖动；1000 条规模已覆盖验证 |
| `panic = "abort"` | 进程内 panic 将直接终止（不再展开栈）。业务路径均以 `Result` 返回错误，本轮未发现依赖 panic 展开的逻辑；后续新增代码不要依赖 `catch_unwind` |
| 防抖带来的单字符延迟 | 单字符搜索从 133 ms 升到 159 ms（人类感知阈值内）；如需更快可降到 100 ms，但会牺牲一部分调用合并收益 |
| 离线包体积 | 286.71 MiB，主要为内嵌 WebView2 离线安装器；仅建议离线场景分发 |

---

## 8. 复现命令

```bash
# 前端与后端检查
npm run build
cargo check --manifest-path src-tauri/Cargo.toml --all-targets

# 单元测试（自启路径解析/安装器拒绝、explorer /select 参数、扫描跳过原因）
cargo test --manifest-path src-tauri/Cargo.toml --lib

# 生成 1000 条性能夹具库（写入 %TEMP%\perf-1000.vault）
cargo test --manifest-path src-tauri/Cargo.toml --lib seed_perf_vault -- --ignored --nocapture

# 打包
npm run tauri build                                                              # 在线包
npm run tauri build -- --config src-tauri/tauri.offline.conf.json                # 离线包
```

性能采集脚本与原始数据（`%TEMP%\vault-cdp.ps1`、`%TEMP%\vault-perf.ps1`、`%TEMP%\vault-perf-before.json`、`%TEMP%\vault-perf-after.json`）属于验证脚手架，不随仓库提交。
