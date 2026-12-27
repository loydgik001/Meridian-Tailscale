# Meridian-Tailscale

[English](#english)

同一个 Tailscale 插件提供「端口共享」和「虚拟局域网」两种模式，每次联机选择一种。插件自带用户态 tsnet 节点，每台电脑单独授权。

## 安装和使用

在 FlSteamLua 的「工具 → 游戏联机 → 联机插件管理」选择「安装插件 → 从 GitHub 安装」，粘贴本仓库地址 `https://github.com/loydgik001/Meridian-Tailscale`，核对插件信息后安装。也可以从 [Releases](https://github.com/loydgik001/Meridian-Tailscale/releases/latest) 下载 Windows x64 ZIP 用于本地安装。将 ZIP 或含 `plugin.toml` 的插件文件夹拖到管理页即可预览安装。

1. 双方安装相同版本的插件，选择「Tailscale 联机」，在「插件设置 → 联机账号」中通过浏览器登录同一 tailnet。网络策略需允许双方节点通过 TCP 和 UDP 45542 通信。此处也可刷新登录状态或退出当前节点的账号。
2. 房主在「创建房间」中选择「联机模式」，建房后把邀请码私下发给其他玩家。加入者在「加入房间」中选择相同模式并输入邀请码。房主关闭房间后邀请码失效。
3. 也可在「插件设置」中选择模式。从「联机历史」再次创建或加入时，应用会恢复该次联机的模式。

### 端口共享（默认，`TS1-`）

房主手动选择游戏端口或跟踪程序，也可进房后点击「配置端口」。加入者在「本机端口」中批准要连接的端口，再在游戏中连接 `127.0.0.1` 和显示的本地端口。端口被占用时可更改本地端口，撤销后停止监听。默认逐项批准并在本次会话内记住选择，插件设置可调整本地绑定地址、自动批准和会话记忆。

### 虚拟局域网（`TSL1-`）

双方只需授权 `lan_adapter.exe` 以管理员权限创建临时 Wintun 网卡。加入者可在游戏中搜索局域网房间，或直连大厅显示的房主地址 `10.214.x.1`。此模式暂停端口共享和跟踪。请与信任的玩家组网。

在「核心设置 → 虚拟局域网 → 虚拟网卡」调整子网、MTU、局域网发现和入站防护。选择虚拟局域网模式后，也可从「插件设置 → 虚拟网卡」打开同一侧栏。Tailscale 与 Steam 虚拟局域网共用本机网卡设置，保存后在下次使用虚拟局域网时生效。MTU 留空时，Tailscale 使用 1200 字节。

## 使用 Meridian 命令行

将 ZIP 解压到 `%LOCALAPPDATA%\Meridian\plugins`，确认 `tailscale\plugin.toml` 位于该目录下。双方运行 `meridian login tailscale` 完成授权。用 `meridian host tailscale --mode ports --port tcp:25565 --port udp:25565` 共享游戏端口，访客运行 `meridian join tailscale --mode ports` 后按提示输入邀请码。虚拟局域网模式使用 `--mode lan`，省略端口参数。

## 传输与 SDK

[Go 组件](bridge.go)通过 tsnet 传输 TCP 和 UDP。[Rust 插件](src/main.rs)实现房间和邀请码，按 `request.lan` 选择 SDK 的 `lan` 或 `forwarding` 模块。`lan` 与 Steam 虚拟局域网共用，负责地址分配、虚拟网卡和防火墙。

端口共享和虚拟局域网两种模式下，超过 1236 字节的 SDK 数据报帧都通过现有 TCP 连接传输。端口共享模式的帧包含 7 字节的转发头，因此游戏的 UDP 载荷超过 1229 字节时就会改走 TCP。若房主尚未收到加入者的首个 UDP 包，或已连续 60 秒未收到该玩家的 UDP 包，也会通过 TCP 回复。详见[房间协议](src/room.rs)。

虚拟局域网模式下，加入者用 TCP 握手获得的令牌在 15 秒内完成 UDP 注册，随后每 15 秒发送一次 UDP 保活。

## 构建

在 Windows x64 上安装 Rust MSVC 工具链（1.89 或更高版本）、Go 1.27.4 和 PowerShell 7。将 [Meridian](https://github.com/loydgik001/Meridian) 的 `v0.1.1` 版本与本项目检出到同一父目录。构建时从 `../Meridian/crates/sdk` 引用公共 SDK。

在仓库根目录运行 `pwsh -File ./build.ps1`，生成 `dist/tailscale/` 和 `dist/Meridian-Tailscale-windows-x64.zip`。[构建脚本](build.ps1)会编译 SDK 的 `lan_adapter.exe`，将其与 SDK 自带的 `wintun.dll` 和 `LICENSE.txt` 一起放入插件目录。

[GitHub Actions](.github/workflows/windows.yml) 在每次分支推送、拉取请求或手动运行时测试并生成 Windows x64 安装包。发布时将清单和 Cargo 包版本更新为相同值，在[更新日志](CHANGELOG.md)顶部写入对应的 `## vX.Y.Z` 条目，再推送同名标签。工作流会校验版本，并把测试通过的 ZIP 和 SHA-256 校验文件发布到 GitHub Releases。

## 许可证

Meridian-Tailscale 采用 [GPL-3.0-only](LICENSE)。Tailscale 的 tsnet 采用 BSD-3-Clause，`wintun.dll` 适用 WireGuard LLC 的预编译二进制文件许可证。组件来源和随包许可证文件见[第三方声明](THIRD-PARTY.txt)。

## English

[中文](#meridian-tailscale)

Choose **Port sharing** or **Virtual LAN** for each session in the same Tailscale plugin. The plugin bundles a userspace tsnet node that you authorize separately on each PC.

### Install and play

In FlSteamLua, open **Tools → Multiplayer → Manage multiplayer plugins**, select **Install plugin → Install from GitHub**, paste `https://github.com/loydgik001/Meridian-Tailscale` and review the plugin details. For local installation, download the Windows x64 ZIP from [Releases](https://github.com/loydgik001/Meridian-Tailscale/releases/latest). Drop the ZIP or the extracted folder containing `plugin.toml` onto the same page to install it.

1. Both players install the same plugin version, select Tailscale and sign in to the same tailnet through the browser under Plugin settings → Multiplayer account. Allow TCP and UDP port 45542 between the nodes in the tailnet policy. You can also check sign-in status or sign out of this node here.
2. The host chooses a **Network mode** under **Host a room**, opens the room and privately shares the invite code. Guests select the same mode under **Join a room** and enter the code. It expires when the host closes the room.
3. You can also select the mode in **Plugin settings**. Hosting or joining again from **Session history** restores the mode used for that session.

#### Port sharing (default, `TS1-`)

The host chooses game ports or tracks a program. You can also use **Configure ports** after opening the room. Guests approve the ports they need under **Local ports** and connect in the game to `127.0.0.1` on the displayed local port. Change the local port if it is busy. Revoke an approval to close the listener. By default you approve each port individually and the plugin remembers your choices for this session. Plugin settings let you change the bind address, automatic approval and session memory.

#### Virtual LAN (`TSL1-`)

On each PC, only `lan_adapter.exe` requests administrator privileges to create a temporary Wintun adapter. Guests can discover LAN games or connect directly to the host address `10.214.x.1` shown in the lobby. This mode suspends port sharing and tracking. Play with trusted peers.

Open **Core settings → Virtual LAN → Virtual adapter** to configure the subnet, MTU, LAN discovery and inbound filtering. With virtual LAN mode selected, **Plugin settings → Virtual adapter** opens the same panel. Tailscale and Steam virtual LAN share these settings on your PC. Saved changes apply to your next virtual LAN session. Leave the MTU blank to use Tailscale’s default of 1200 bytes.

### Meridian CLI

Extract the ZIP into `%LOCALAPPDATA%\Meridian\plugins` so the folder contains `tailscale\plugin.toml`. Both players run `meridian login tailscale`. Share a port with `meridian host tailscale --mode ports --port tcp:25565 --port udp:25565`. Guests run `meridian join tailscale --mode ports` and enter the invite code at the prompt. For virtual LAN, use `--mode lan` and omit the port options.

### Transport and SDK

The [Go helper](bridge.go) carries TCP and UDP over tsnet. The [Rust plugin](src/main.rs) handles rooms and invites, using `request.lan` to choose the SDK’s `lan` or `forwarding` module. Steam virtual LAN uses the same `lan` module for address assignment, the virtual adapter and the firewall.

In both port sharing and virtual LAN modes, SDK datagram frames larger than 1236 bytes travel over the existing TCP connection. Port sharing adds a 7-byte forwarding header, so game UDP payloads larger than 1229 bytes use TCP. The host also replies over TCP if it has yet to receive a guest’s first UDP packet or if 60 seconds have passed since that guest’s last UDP packet. See the [room protocol](src/room.rs).

In virtual LAN mode, guests register the UDP path within 15 seconds using a token from the TCP handshake. They then send a UDP keepalive every 15 seconds.

### Build

Install the Rust MSVC toolchain (1.89 or later), Go 1.27.4 and PowerShell 7 on Windows x64. Check out [Meridian](https://github.com/loydgik001/Meridian) at `v0.1.1` alongside this project. The build uses the SDK at `../Meridian/crates/sdk`.

Run `pwsh -File ./build.ps1` from the repository root to produce `dist/tailscale/` and `dist/Meridian-Tailscale-windows-x64.zip`. The [build script](build.ps1) compiles `lan_adapter.exe` from the SDK and packages it alongside the SDK’s `wintun.dll` and `LICENSE.txt` in the plugin directory.

[GitHub Actions](.github/workflows/windows.yml) tests and packages the plugin for Windows x64 on branch pushes, pull requests and manual runs. To release, match the manifest and Cargo package versions, add the corresponding `## vX.Y.Z` entry at the top of the [changelog](CHANGELOG.md) and push that tag. The workflow checks the versions and publishes the tested ZIP and its SHA-256 checksum to GitHub Releases.

### License

Meridian-Tailscale is licensed under [GPL-3.0-only](LICENSE). Tailscale’s tsnet uses BSD-3-Clause. The Wintun DLL is covered by WireGuard LLC’s Prebuilt Binaries License. See the [third-party notices](THIRD-PARTY.txt) for component sources and license files in the ZIP.
