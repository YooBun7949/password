# 密码库

本地密码管理器桌面应用（Tauri 2 + React + TypeScript + Vite），纯本地运行，不发起网络请求。

## 开发

```bash
npm install
npm run tauri dev
```

## 构建

```bash
npm run build        # 仅前端产物 -> dist/
npm run tauri build  # 打包桌面安装包 -> src-tauri/target/release/bundle/
```

## 环境说明

本机 Rust 安装在非默认位置，调用 cargo 前需显式设置：

```bash
RUSTUP_HOME=H:\development\tools\rust
CARGO_HOME=H:\development\tools\cargo
# 可执行文件：H:\development\tools\cargo\bin\cargo.exe
```
