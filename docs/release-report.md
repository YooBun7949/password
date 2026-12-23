# 发布报告：隐藏即锁、开机自启、双安装包与体积/性能优化

- 版本：0.1.0（Windows 10/11 x64，Tauri 2 + React 19 + WebView2）
- 基线：`03af7c4`（上一轮 release 产物：`password-vault.exe` 5,840,896 B、在线安装包 2,004,690 B）
- 本轮代码签名未接入（无证书），已在「签名待办」中列出所需材料与接入点
- 验证数据均在独立临时库 `%TEMP%\perf-1000.vault`（1000 条条目、Argon2id 64 MiB / t=3 / p=4）上采集，未触碰真实库 `H:\password\密码库.vault`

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
| `src-tauri/Cargo.toml` | 新增依赖 `tauri-plugin-autostart = "2"` |
| `src-tauri/src/lib.rs` | 注册 `tauri_plugin_autostart`；新增 `apply_install_autostart()`：启动时若存在安装器留下的标记文件 `%APPDATA%\com.password.vault\autostart-on-first-run`，则调用插件 `enable()` 并删除标记 |
| `src-tauri/src/commands.rs` | 新增 `autostart_enabled`（`is_enabled()` 直读注册表）与 `set_autostart`（`enable()`/`disable()` 后回读真实状态） |
| `src-tauri/nsis/hooks.nsh`（新增） | `NSIS_HOOK_PREFINISHPAGE`：在安装最后一页前插入「启动选项」自定义页，复选框「开机自动启动（仅当前用户）」默认不勾；勾选仅写标记文件，自启项由应用首启动写入，保证与插件行为一致。`NSIS_HOOK_POSTUNINSTALL`：清理 `HKCU\...\Run\密码库`、`StartupApproved\Run\密码库`、旧名 `password-vault` 与标记文件 |
| `src-tauri/tauri.conf.json` | `bundle.windows.nsis.installerHooks = "nsis/hooks.nsh"` |
| `src/App.tsx`、`src/lib/vault.ts` | 设置弹窗新增「开机自动启动（仅当前用户）」，状态以注册表为准 |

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

自启项实际写在 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，值名是**产品名「密码库」**（`tauri-plugin-autostart` 使用 `package_info().name`），值内容为带引号的 exe 绝对路径；同时写入 `Explorer\StartupApproved\Run\密码库`（任务管理器可见且为启用状态）。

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

## 5. 代码签名待办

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

## 6. 遗留风险

| 风险 | 说明 / 缓解 |
| --- | --- |
| 卸载只清理 HKCU 自启项 | `auto-launch` 默认 Dynamic 模式：应用以管理员身份运行时可能把自启项写进 `HKLM\...\Run`；每次用户安装默认非提权，正常路径写 HKCU。若曾提权运行，HKLM 项需手动删除（可在报告/帮助中说明，或后续改为固定 CurrentUser 模式） |
| 应用内关闭自启后 `StartupApproved` 残留 | `disable()` 只删 `Run` 值，`StartupApproved\Run` 值可能残留（不影响启动，仅任务管理器里留一条记录）；卸载钩子已显式清理 |
| 虚拟列表行高为常量 | 分组头 46 px / 条目 106 px / 带 TOTP 126 px 是按当前样式实测校准；若后续改条目样式（新增行、字号）需同步更新常量，否则会出现行间空白或裁切 |
| 行数 ≤120 时不启用虚拟列表 | 保持原有渲染路径，避免小列表出现定位抖动；1000 条规模已覆盖验证 |
| `panic = "abort"` | 进程内 panic 将直接终止（不再展开栈）。业务路径均以 `Result` 返回错误，本轮未发现依赖 panic 展开的逻辑；后续新增代码不要依赖 `catch_unwind` |
| 防抖带来的单字符延迟 | 单字符搜索从 133 ms 升到 159 ms（人类感知阈值内）；如需更快可降到 100 ms，但会牺牲一部分调用合并收益 |
| 离线包体积 | 286.71 MiB，主要为内嵌 WebView2 离线安装器；仅建议离线场景分发 |

---

## 7. 复现命令

```bash
# 前端与后端检查
npm run build
cargo check --manifest-path src-tauri/Cargo.toml --all-targets

# 生成 1000 条性能夹具库（写入 %TEMP%\perf-1000.vault）
cargo test --manifest-path src-tauri/Cargo.toml --lib seed_perf_vault -- --ignored --nocapture

# 打包
npm run tauri build                                                              # 在线包
npm run tauri build -- --config src-tauri/tauri.offline.conf.json                # 离线包
```

性能采集脚本与原始数据（`%TEMP%\vault-cdp.ps1`、`%TEMP%\vault-perf.ps1`、`%TEMP%\vault-perf-before.json`、`%TEMP%\vault-perf-after.json`）属于验证脚手架，不随仓库提交。
