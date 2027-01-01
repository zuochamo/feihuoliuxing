# 飞火流星 开发文档

本文档目录用于存放项目的开发、构建、打包与发布说明。

## 项目结构

```text
e:\feihuoliuxing\
├─ FanControlFlatRust\          主程序（Rust + egui/eframe）
│  ├─ src\
│  │  ├─ main.rs                程序入口、提权、硬件线程启动
│  │  ├─ ui.rs                  界面与交互逻辑
│  │  ├─ model.rs               配置模型与版本常量
│  │  ├─ config.rs              配置文件读写
│  │  ├─ curve.rs               风扇曲线计算
│  │  ├─ update.rs              应用内更新检查与安装包启动
│  │  ├─ store.rs               软件商店
│  │  ├─ uninstall.rs           软件卸载与残留扫描
│  │  ├─ startup.rs             启动项管理
│  │  ├─ junk.rs                垃圾清理
│  │  ├─ bench.rs               跑分测试
│  │  ├─ tray.rs                系统托盘
│  │  ├─ wallpaper.rs           壁纸相关
│  │  ├─ win.rs                 Windows API 封装
│  │  └─ hw\                    硬件访问（NCT、CPU、GPU、NVMe、SMART 等）
│  ├─ installer\                安装/更新程序（独立 Rust crate）
│  ├─ resources\                图标、内置资源文件
│  ├─ tools\                    构建与资源编译工具
│  ├─ package.ps1               一键打包并发布更新
│  ├─ Cargo.toml
│  └─ target\                   编译输出（不提交）
├─ docs\                        开发文档
├─ R0FeiHuoLiuXing.sys          便携版驱动文件
└─ 飞火流星.exe                  便携版主程序
```

## 开发环境

- Windows 10/11 x64
- Rust 工具链（stable）
- PowerShell 5.1 或更高
- 硬件监控与风扇控制需要管理员权限

## 构建与运行

在 `FanControlFlatRust` 目录执行：

```powershell
cargo check --offline
cargo run --release
```

主程序编译产物：

```text
FanControlFlatRust\target\release\FeiHuoLiuXing.exe
```

## 打包安装包并发布更新

打包脚本：`FanControlFlatRust\package.ps1`

```powershell
cd e:\feihuoliuxing\FanControlFlatRust
powershell -NoProfile -ExecutionPolicy Bypass -File .\package.ps1
```

可选参数：

```powershell
# 自定义更新说明
.\package.ps1 -Notes "修复已知问题并优化体验。"

# 只生成到 dist，不发布到更新源
.\package.ps1 -NoPublish

# 临时指定其他更新源目录
.\package.ps1 -UpdateSource "Z:\C软件整理\feihuoliuxing"
```

脚本执行流程：

1. 从 `Cargo.toml` 读取版本号。
2. 执行 `cargo build --release` 生成主程序。
3. 构建 `installer` 安装程序，并把主程序内嵌进安装包。
4. 生成 `dist\FeiHuoLiuXing_Setup_<版本>.exe` 与 `dist\update.json`。
5. 默认把安装包和更新清单发布到 `Z:\C软件整理\feihuoliuxing`。

发布新版本时请同步修改以下位置的版本号：

- `FanControlFlatRust\VERSION`：界面显示、更新判断与安装包文件名使用的版本号（如 `0.2.01`）
- `FanControlFlatRust\Cargo.toml` 中的 `version`：Cargo 要求合法 semver，不能含前导零（如 `0.2.1`）
- `FanControlFlatRust\resources\app.rc` 中的 `FILEVERSION` / `FileVersion` / `ProductVersion`
- `FanControlFlatRust\installer\Cargo.toml` 中的 `version`（仅影响安装程序自身版本）

发布后，旧版本程序在“设置 → 软件更新”中检查更新即可读取新的 `update.json`。

## 更新源格式

更新源目录默认：

```text
Z:\C软件整理\feihuoliuxing\
├─ update.json
└─ FeiHuoLiuXing_Setup_0.2.0.exe
```

`update.json` 示例：

```json
{
  "version": "0.2.0",
  "file": "FeiHuoLiuXing_Setup_0.2.0.exe",
  "notes": "新增软件更新功能；修复已知问题。"
}
```

更新流程：

1. 程序读取 `update.json`，按版本号比较判断是否有新版本。
2. 点击“立即更新”后，将安装包复制到临时目录。
3. 启动安装程序（静默更新模式），等待当前进程退出后覆盖主程序并重启。

安装程序常用参数：

```text
--silent          静默安装/卸载
--update          覆盖更新模式
--dir <目录>      指定安装目录
--pid <PID>       等待指定进程退出
--uninstall       卸载
--launch          安装完成后启动程序
--extract <目录>  仅释放内嵌主程序（用于校验）
--version         输出版本
```

## 软件商店安装与备用下载源

`resources\store.json` 中每款软件的安装字段：

| 字段 | 说明 |
|------|------|
| `winget` | winget 包 ID，安装/更新时优先调用 `winget install/upgrade` |
| `download_url` | 官方直链，winget 不可用时直接下载安装 |
| `mirrors` | 可选，备用镜像地址数组（按顺序尝试），适合国内镜像站点 |
| `sha256` | 可选，安装包 SHA256（小写十六进制）；配置后下载完成会校验，不一致则丢弃并换下一个源 |
| `file_name` / `silent_args` | 本地保存的文件名与静默安装参数 |

安装/更新兜底流程（`src\store.rs`）：

1. 先执行 `winget install/upgrade`；成功直接结束。
2. winget 失败时（例如官方下载地址跳转的镜像返回 403 Forbidden，退出码 `-2145844845` / `0x80190193`），自动改用备用下载源：
   winget 清单里的安装包直链（`winget show` 解析，带官方 SHA256）→ `store.json` 的 `mirrors` → `download_url`。
3. 下载使用浏览器 UA（部分高校镜像会拒绝 curl 默认 UA）；若某源返回的是镜像选择网页（如 `get.videolan.org`），会从网页里提取同名安装包直链继续尝试。
4. 校验 SHA256（清单或 `sha256` 字段有值时）后静默安装；全部源都失败才报错，并附上 winget 原始错误与各下载源失败原因。
5. 自动更新（`upgrade`）仅在 winget 属下载/网络类失败时启用兜底，且只使用 winget 清单中指向新版本的直链，不使用会锁定旧版本的 `download_url`。

## 开发者模式

在“设置 → 开发者模式”中开启，或在启动时添加 `--dev` 参数临时开启。

开启后侧边栏会出现“开发者”页面，可查看：

- 版本、PID、程序路径、配置文件路径、采样周期等运行状态
- 硬件初始化状态、传感器数量、采样耗时与控制通道原始读数
- 原始硬件快照（Debug）与当前配置 JSON
- 一键导出诊断信息到 `%APPDATA%\飞火流星\diagnostics.txt`
- 复制配置 JSON、打开配置目录

## 配置与数据

- 配置文件由 `config.rs` 管理，位于用户配置目录。
- 退出程序时会将受控风扇恢复为默认（BIOS）策略。
- 安装版卸载时保留用户配置，仅移除程序文件、快捷方式与卸载注册表项。

## 硬件与权限说明

- 风扇控制与传感器读取依赖内置 WinRing0 驱动，需要管理员权限。
- 程序启动时会自动请求提权。
- 支持平台与硬件能力取决于 `src\hw\` 下的探测实现。

## 文档约定

后续开发文档统一放入 `docs\` 目录，建议按主题拆分，例如：

- `architecture.md`：模块架构与数据流
- `hardware.md`：硬件探测与风扇控制说明
- `release.md`：版本发布与更新流程
- `changelog.md`：版本变更记录
