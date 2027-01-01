# 飞火流星 · Ubuntu / Linux 版

纯 Rust 编写的硬件监控与系统工具箱，同一套源码通过 `cfg` 条件编译同时支持 Windows 与 Ubuntu（Linux）。

## 系统要求

- Ubuntu 22.04 LTS 及以上（其他现代 Linux 发行版亦可运行）
- 运行 GUI 需要 X11 或 Wayland 桌面环境（XWayland 亦可）
- 建议安装 `lm-sensors`、`smartmontools`，以获取完整的温度与硬盘健康信息
- 部分传感器读取需要 root 权限（`sudo ./FeiHuoLiuXing`）；软件安装 / 卸载 / 更新会通过 `pkexec` 弹出授权窗口

## 构建

```bash
cd FanControlFlatRust
cargo build --release
# 产物：target/release/FeiHuoLiuXing
```

运行：

```bash
./target/release/FeiHuoLiuXing            # 启动图形界面
./target/release/FeiHuoLiuXing --probe probe.txt        # 无界面硬件探测
./target/release/FeiHuoLiuXing --bench-probe bench.txt /tmp   # 无界面跑分
```

生成 .deb 安装包：

```bash
cd FanControlFlatRust
./package_ubuntu.sh
# 产物：dist/ubuntu/FeiHuoLiuXing_<版本>_amd64.deb 与 dist/ubuntu/FeiHuoLiuXing
sudo apt install ./dist/ubuntu/FeiHuoLiuXing_<版本>_amd64.deb
```

## Ubuntu 软件商店（自动适配）

- 启动时通过 `/etc/os-release` 识别当前发行版，Linux 版本自动加载内置的 **Ubuntu 软件目录**（`resources/store_ubuntu.json`，68 款软件，覆盖 AI 工具、浏览器、压缩解压、影音播放、社交通讯、办公效率、图形图像、网络工具、系统工具、开发工具 11 个分类）。
- 每条软件记录 `manager`（`apt` / `snap` / `flatpak`）与包名：
  - `apt`：`apt-get install -y <包名>` 安装，`apt list --upgradable` 检测更新；
  - `snap`：`snap install <包名>` 安装 / 更新，`snap refresh --list` 检测更新；
  - `flatpak`：`flatpak install -y flathub <应用ID>` 安装 / 更新，`flatpak remote-ls --updates` 检测更新。
- 非 root 运行时通过 `pkexec` 提权执行；若系统缺少对应包管理器，会回退为打开官网。
- 已安装状态通过与「软件卸载」页相同的 `dpkg-query` / `snap list` / `flatpak list` 结果自动比对。

## 各页面在 Ubuntu 下的实现

| 页面 | Linux 实现 |
|---|---|
| 监控 / 风扇控制 | 读取 `/sys/class/hwmon`（coretemp / k10temp / nct6775 / it87 等）、`/proc/stat`（CPU 负载）、`/proc/cpuinfo`（频率）；**只读，不写入 PWM**，暂不支持调速曲线 |
| 硬件信息 / 硬件参数 | `/proc/cpuinfo`、`/sys/devices/system/cpu`、`/sys/class/dmi/id`、`/proc/meminfo` 等 |
| 显卡信息 | `/sys/class/drm/card*/device`、hwmon、可选 `nvidia-smi`；无独立显卡时不显示 |
| 硬盘信息 | `/sys/block/*`、`/proc/mounts`、hwmon 温度，可选 `smartctl` 读 S.M.A.R.T. |
| 性能跑分 | CPU 单/多核、内存带宽/延迟、磁盘顺序/随机读写；GPU 算力项暂不测试（会给出说明） |
| 软件商店 | Ubuntu 软件目录（apt / snap / flatpak），自动识别系统并适配 |
| 软件卸载 | `dpkg-query` / `snap list` / `flatpak list` 扫描；`apt-get remove` / `snap remove` / `flatpak uninstall` 卸载；残留扫描 ~/.config、~/.cache、~/.local/share |
| 开机启动 | `~/.config/autostart` 与 `/etc/xdg/autostart` 的 `.desktop` 文件，可启用 / 禁用 / 删除用户条目 |
| 垃圾清理 | /tmp、/var/tmp、浏览器缓存、/var/cache/apt/archives、/var/crash、回收站（~/.local/share/Trash） |
| 设置 | 配置目录改为 `~/.config/飞火流星/`（遵循 XDG）；开机自启写入 `~/.config/autostart/feihuoliuxing.desktop` |
| 应用更新 | 读取更新源 `update.json`，下载 `.deb` 后通过 `apt-get install` 覆盖安装 |
| 系统托盘 | Linux 版暂不提供（窗口最小化到托盘不可用） |

## 与 Windows 版的差异

- 不支持风扇调速 / 风扇曲线（没有 WinRing0 驱动，Linux 下不直接写 Super I/O 寄存器）。
- 没有系统托盘图标。
- 性能跑分不包含 GPU 算力项。
- 软件商店与卸载的条目来自 dpkg / snap / flatpak，而非注册表。
