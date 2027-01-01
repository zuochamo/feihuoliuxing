# 飞火流星 (FeiHuoLiuXing)

纯 Rust 编写的 Windows 单文件硬件监控与系统工具箱，对标图吧工具箱的轻量替代方案：**不到 6MB、免安装、不捆绑、不拼凑**。

## 下载

- **推荐：GitHub Release 下载页**：https://github.com/zuochamo/feihuoliuxing/releases
- **便携版单文件**：[FeiHuoLiuXing_Portable.exe](https://github.com/zuochamo/feihuoliuxing/releases/download/v0.2.01/FeiHuoLiuXing_Portable.exe)（约 5.5 MB，直接运行；需管理员权限加载内置 WinRing0 驱动）
- **安装包**：[FeiHuoLiuXing_Setup_0.2.01.exe](https://github.com/zuochamo/feihuoliuxing/releases/download/v0.2.01/FeiHuoLiuXing_Setup_0.2.01.exe)（约 5.9 MB，支持静默安装 / 覆盖更新 / 卸载）

> 当前版本：`0.2.01` · Windows 10/11 x64 · 免费使用。硬件监控与风扇控制需要管理员权限。

## 功能

- **硬件监控**：温度、转速、负载一屏看清；CPU / 主板 / 内存 / 显卡 / 硬盘（含通电时间）一键查清
- **风扇曲线**：按温度自动调速；退出时恢复 BIOS 默认策略
- **系统工具箱**：软件商店、强力卸载与残留清理、开机启动管理、垃圾清理、性能跑分
- **其他**：系统托盘、壁纸、开发者模式、应用内自更新

## 快捷使用

下载 `飞火流星.exe` 后右键「以管理员身份运行」即可；便携版需与 `R0FeiHuoLiuXing.sys` 放在同一目录，或使用安装包版本。

命令行参数：`--probe` / `--bench-probe`（无界面探测）、`--no-elevate`（跳过自我提权）、`--dev`（开发者模式）。

## 从源码构建

```powershell
cd FanControlFlatRust
cargo build --release
# 产物：FanControlFlatRust\target\release\FeiHuoLiuXing.exe
```

一键打包安装包并生成更新源：

```powershell
cd FanControlFlatRust
powershell -NoProfile -ExecutionPolicy Bypass -File .\package.ps1
```

更详细的模块结构、更新源格式、开发者模式说明见 [docs/README.md](docs/README.md)。

## Ubuntu / Linux 版

同一套源码通过 `cfg` 条件编译同时支持 Windows 与 Ubuntu（Linux），Linux 下各模块位于 `FanControlFlatRust/src/linux/`，界面与 Windows 版保持一致。

```bash
cd FanControlFlatRust
cargo build --release          # 产物：target/release/FeiHuoLiuXing
./package_ubuntu.sh            # 生成 dist/ubuntu/FeiHuoLiuXing_<版本>_amd64.deb 与便携二进制
sudo apt install ./dist/ubuntu/FeiHuoLiuXing_<版本>_amd64.deb
```

- **自动适配 Ubuntu 软件商店**：启动时读取 `/etc/os-release` 识别发行版，Linux 版自动加载内置 Ubuntu 软件目录（`resources/store_ubuntu.json`，68 款软件），按条目类型调用 `apt` / `snap` / `flatpak` 安装、更新与检测已安装状态，非 root 时通过 `pkexec` 提权。
- **系统信息**：从 sysfs / procfs 读取温度、风扇、负载、CPU / 主板 / 内存 / 显卡 / 硬盘信息；硬盘健康可选调用 `smartctl`。
- **软件卸载 / 开机启动 / 垃圾清理**：分别基于 dpkg / snap / flatpak、`~/.config/autostart` 与 `/etc/xdg/autostart`、`/tmp` 与 `~/.cache` 等 Linux 路径实现。
- **与 Windows 版的差异**：不支持风扇 PWM 调速（只读）、无系统托盘、性能跑分跳过 GPU 项；详见 `FanControlFlatRust/linux/README.md`。

> Linux 适配尚未在 Windows 上回归实际打包，但已通过 `cargo check --target x86_64-pc-windows-msvc` 编译检查。

## 注意事项

- 依赖内嵌 WinRing0 驱动（`resources/WinRing0x64.sys`，运行期释放为 `R0FeiHuoLiuXing.sys`），部分杀软可能报毒，属驱动级硬件访问的常见误报。
- 风扇控制能力取决于主板/Super I/O 芯片支持情况；如读不到传感器，监控与其余工具仍可正常使用。
- 本项目不是图吧工具箱的重构或分支，只是思路相近的单文件轻量替代方案。

## 许可说明

本项目暂未指定统一开源许可证；源码供学习参考，第三方依赖及内嵌的 WinRing0 驱动各自遵循其原许可证。
