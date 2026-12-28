# Meridian-Tailscale

[English](#english)

Meridian-Tailscale 是 Windows x64 联机插件。每台电脑单独授权随包的用户态 tsnet 节点，即可在同一 tailnet 内共享游戏端口或组建虚拟局域网。

## 安装和使用

在 FlSteamLua 的「工具 → 游戏联机 → 联机插件管理」中，拖入本地构建的 Windows x64 ZIP 或含 `plugin.toml` 的插件文件夹。安装[正式版本](https://github.com/loydgik001/Meridian-Tailscale/releases)时，也可选择「安装 → 从 GitHub 安装」，粘贴 `https://github.com/loydgik001/Meridian-Tailscale`。请在预览中核对版本，所有玩家使用相同版本。以下说明适用于 0.2.0。

选择「Tailscale 联机」，点击右上角的头像打开「玩家资料」，通过浏览器授权同一 tailnet，也可在此刷新登录状态或退出该节点的账号。访问策略需允许节点间通过 TCP 和 UDP 45542 通信。房间按已授权节点的 `NodeID` 识别成员，显示节点名称。

房主在「插件设置」或「创建房间」中选择「联机模式」，建房后把邀请码私下发给其他玩家。加入者在「加入房间」中输入完整邀请码，插件会自动选择对应的联机模式。如果房间设有密码，按提示输入密码。从「联机历史」再次联机时会恢复该次联机的模式。房主关闭房间后邀请码失效。

### 端口共享（默认，`TS2-`）

房主可手动共享多个 TCP 和 UDP 端口、跟踪游戏进程，或先建空房，等游戏启动后点击「配置端口」。加入者在「本机端口」逐项批准，在游戏中连接显示的地址和本地端口。默认地址为 `127.0.0.1`。端口被占用时可更改本地端口，撤销批准后停止监听。默认在本次会话中记住选择。可在「插件设置」中调整绑定地址、自动批准和记忆选项。

### 虚拟局域网（`TSL2-`）

每台电脑需授权 `lan_adapter.exe` 以管理员权限创建临时 Wintun 网卡。游戏可通过广播或组播发现局域网房间，也可直连房间页「游戏地址」显示的房主虚拟地址 `10.214.x.1`。此模式暂停端口共享和跟踪。请与信任的玩家组网。

在「核心设置 → 虚拟局域网 → 虚拟网卡」调整子网、MTU、游戏发现和入站防护。选择虚拟局域网后，也可从「插件设置 → 虚拟网卡」进入。Steam、EasyTier 和 Tailscale 共用这些本机设置，下次使用虚拟局域网时生效。MTU 留空时，Tailscale 使用 1200 字节。

## 房间管理与延迟测试

每间房可容纳 2–17 人（含房主，默认 8 人）。所有成员都可在「房间聊天」中发言。房主在「房间设置」中修改名称、人数上限和密码后立即生效。密码输错次数和计数时段可在「插件设置」中调整，默认每个节点 60 秒内 5 次。

点击成员卡片查看「成员资料」。房主右键点击成员可将其移出或封禁。被移出的成员可重新加入，封禁持续到房主在「封禁名单」中解除封禁或关闭房间。

成员卡片和资料显示当前链路，包括「P2P 直连」「中继」「经房主转发」或「链路未知」。在「房间成员」标题旁点击「测试与所有成员的延迟」。要单独测试一人，右键点击成员或打开「成员资料」，选择「测试延迟」。每人的测试独立计时，5 秒超时。端到端往返延迟包含加入者之间经房主转发的时间。「传输层 Ping」反映底层连接的延迟。

## 使用 Meridian 命令行

将 ZIP 解压到 `%LOCALAPPDATA%\Meridian\plugins`，确认该目录下有 `tailscale\plugin.toml`。每台电脑运行 `meridian login tailscale` 完成授权。

- 房主运行 `meridian host tailscale --mode ports --port tcp:7777 --port udp:27015` 共享两个端口。
- 加入者运行 `meridian join tailscale --mode ports`，按提示输入邀请码。进房后用 `bind tcp:7777` 批准端口，或用 `bind udp:27015 27016` 将 UDP 端口改绑到本地 27016。
- 使用虚拟局域网时，双方改用 `--mode lan` 并省略端口参数。设置或输入房间密码时追加 `--password`。
- 在房间中用 `ping [ID]` 测试延迟。省略 ID 可测试全员，指定成员 ID 可单独测试。输入 `members` 查看 ID。

## 传输与 SDK

[Go 组件](bridge.go)通过 tsnet 传输 TCP 和 UDP，并根据[节点状态](links.go)识别直连和中继。[Rust 插件](src/main.rs)生成邀请码，将节点接入 Meridian SDK 的 `room` 模块。`forwarding` 负责端口共享，`lan` 负责虚拟地址分配、网卡和防火墙。

端口共享和虚拟局域网两种模式下，超过 1236 字节的 SDK 数据报帧都通过现有 TCP 连接传输。端口共享模式的帧包含 7 字节的转发头，因此游戏的 UDP 载荷超过 1229 字节时就会改走 TCP。若房主尚未收到加入者的首个 UDP 包，或已连续 60 秒未收到该玩家的 UDP 包，也会通过 TCP 回复。传输逻辑见 Meridian SDK 的 `crates/sdk/src/room/overlay.rs`。

虚拟局域网模式下，加入者用 TCP 握手获得的令牌在 15 秒内完成 UDP 注册，随后每 15 秒发送一次 UDP 保活。

## 构建

在 Windows x64 上安装 Rust MSVC 工具链（1.89 或更高版本）、Go 1.27.4 和 PowerShell 7。将 [Meridian](https://github.com/loydgik001/Meridian) 与本项目检出到同一父目录，选用符合 [Cargo.toml](Cargo.toml) 要求的 SDK 版本。构建时从 `../Meridian/crates/sdk` 引用公共 SDK。

在仓库根目录运行 `pwsh -File ./build.ps1`，生成 `dist/tailscale/` 和 `dist/Meridian-Tailscale-windows-x64.zip`。[构建脚本](build.ps1)会编译 SDK 的 `lan_adapter.exe`，将其与 SDK 自带的 `wintun.dll` 和 `LICENSE.txt` 一起放入插件目录。

[GitHub Actions](.github/workflows/windows.yml) 在每次分支推送、拉取请求或手动运行时测试并生成 Windows x64 安装包。发布时将清单和 Cargo 包版本更新为相同值，在[更新日志](CHANGELOG.md)顶部写入对应的 `## vX.Y.Z` 条目，再推送同名标签。工作流会校验版本，并把测试通过的 ZIP 和 SHA-256 校验文件发布到 GitHub Releases。

## 许可证

Meridian-Tailscale 采用 [GPL-3.0-only](LICENSE)。Tailscale 的 tsnet 采用 BSD-3-Clause，`wintun.dll` 适用 WireGuard LLC 的预编译二进制文件许可证。组件来源和随包许可证文件见[第三方声明](THIRD-PARTY.txt)。

## English

[中文](#meridian-tailscale)

Meridian-Tailscale is a Windows x64 multiplayer plugin. Authorize the bundled userspace tsnet node on each PC to share game ports or create a virtual LAN on the same tailnet.

### Install and play

In FlSteamLua, open **Tools → Multiplayer → Manage multiplayer plugins**. Drop in a locally built Windows x64 ZIP or the plugin folder containing `plugin.toml`. To install a [published release](https://github.com/loydgik001/Meridian-Tailscale/releases), you can also choose **Install → Install from GitHub** and paste `https://github.com/loydgik001/Meridian-Tailscale`. Check the version in the preview and use the same version on every PC. These instructions cover 0.2.0.

Select **Tailscale** and click the avatar in the top right to open **Player profile**. Authorize each node on the same tailnet in a browser. You can also refresh the status or sign out of the node here. Allow TCP and UDP port 45542 between nodes in the tailnet policy. The room identifies members by the authorized node’s `NodeID` and displays the node name.

The host chooses **Network mode** in **Plugin settings** or **Host a room** and privately shares the invite code. Guests enter the full code and any room password under **Join a room**. The code selects the network mode automatically. Reconnecting from **Session history** restores the previous mode. The code expires when the host closes the room.

#### Port sharing (default, `TS2-`)

Hosts can share multiple TCP and UDP ports, track game processes or start with an empty room and select **Configure ports** after the game starts. Guests approve each port under **Local ports** and connect in the game to the displayed address and local port. The default address is `127.0.0.1`. Change the local port if it is busy. Revoke an approval to close the listener. The plugin remembers your choices for this session by default. Use **Plugin settings** to change the bind address, automatic approval and session memory.

#### Virtual LAN (`TSL2-`)

On each PC, grant `lan_adapter.exe` administrator privileges to create a temporary Wintun adapter. Games can discover LAN rooms through broadcast or multicast, or connect directly to the host’s virtual address `10.214.x.1` under **Game address** on the room page. This mode pauses port sharing and tracking. Play with trusted peers.

Open **Core settings → Virtual LAN → Virtual adapter** to configure the subnet, MTU, game discovery and inbound filtering. With virtual LAN selected, **Plugin settings → Virtual adapter** opens the same panel. Steam, EasyTier and Tailscale share these settings on your PC. Changes apply to your next virtual LAN session. Leave the MTU blank to use Tailscale’s default of 1200 bytes.

### Room controls and latency tests

Rooms support chat and 2–17 players including the host (default 8). Changes to the room name, capacity and password in **Room settings** take effect immediately. Hosts can set the failed password attempt limit and time window in **Plugin settings**. The default is five attempts per node in 60 seconds.

Click a member card to open **Member details**. Hosts can right-click a member to kick or ban them. Kicked players can rejoin. A ban lasts until the host lifts it under **Banned players** or closes the room.

Member cards and details show **Direct P2P**, **Relay**, **Via host** or **Unknown route**. Select **Test latency to all members** beside **Members**. To test one player, right-click their card or open **Member details** and select **Test latency**. Each test times out independently after 5 seconds. End-to-end RTT includes the trip through the host between guests. **Transport ping** measures the underlying connection.

### Meridian CLI

Extract the ZIP into `%LOCALAPPDATA%\Meridian\plugins` so that it contains `tailscale\plugin.toml`. Run `meridian login tailscale` on each PC to authorize it.

- The host runs `meridian host tailscale --mode ports --port tcp:7777 --port udp:27015` to share two ports.
- Guests run `meridian join tailscale --mode ports` and enter the invite code at the prompt. In the room, use `bind tcp:7777` to approve a port or `bind udp:27015 27016` to remap UDP to local port 27016.
- For virtual LAN, use `--mode lan` on both sides and omit the port options. Add `--password` to set or enter a room password.
- In a room, use `ping [ID]` to test latency. Omit the ID to test everyone or specify a member ID to test one player. Enter `members` to list IDs.

### Transport and SDK

The [Go helper](bridge.go) carries TCP and UDP over tsnet and checks [node status](links.go) for direct and relayed paths. The [Rust plugin](src/main.rs) generates invitations and connects nodes to the Meridian SDK’s `room` module. The SDK’s `forwarding` module handles port sharing and `lan` manages address assignment, the virtual adapter and the firewall.

In both port sharing and virtual LAN modes, SDK datagram frames larger than 1236 bytes travel over the existing TCP connection. Port sharing adds a 7-byte forwarding header, so game UDP payloads larger than 1229 bytes use TCP. The host also replies over TCP if it has yet to receive a guest’s first UDP packet or if 60 seconds have passed since that guest’s last UDP packet. See `crates/sdk/src/room/overlay.rs` in the Meridian SDK.

In virtual LAN mode, guests register the UDP path within 15 seconds using a token from the TCP handshake. They then send a UDP keepalive every 15 seconds.

### Build

Install the Rust MSVC toolchain (1.89 or later), Go 1.27.4 and PowerShell 7 on Windows x64. Check out [Meridian](https://github.com/loydgik001/Meridian) alongside this project and choose an SDK version that meets the requirement in [Cargo.toml](Cargo.toml). The build uses the SDK at `../Meridian/crates/sdk`.

Run `pwsh -File ./build.ps1` from the repository root to produce `dist/tailscale/` and `dist/Meridian-Tailscale-windows-x64.zip`. The [build script](build.ps1) compiles `lan_adapter.exe` from the SDK and packages it alongside the SDK’s `wintun.dll` and `LICENSE.txt` in the plugin directory.

[GitHub Actions](.github/workflows/windows.yml) tests and packages the plugin for Windows x64 on branch pushes, pull requests and manual runs. To release, match the manifest and Cargo package versions, add the corresponding `## vX.Y.Z` entry at the top of the [changelog](CHANGELOG.md) and push that tag. The workflow checks the versions and publishes the tested ZIP and its SHA-256 checksum to GitHub Releases.

### License

Meridian-Tailscale is licensed under [GPL-3.0-only](LICENSE). Tailscale’s tsnet uses BSD-3-Clause. WireGuard LLC’s Prebuilt Binaries License covers `wintun.dll`. See the [third-party notices](THIRD-PARTY.txt) for component sources and license files in the ZIP.
