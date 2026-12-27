# Meridian-Tailscale 更新日志 / Changelog

## v0.1.1

### 中文

- 端口共享时改用 TCP 传输较大的 UDP 数据报。
- 房主缺少有效的 UDP 回传地址时，改用 TCP 发送回复。
- 修复半关闭的 TCP 连接长期占用转发名额的问题。

### English

- Port sharing now carries large UDP datagrams over TCP.
- Hosts now send replies over TCP when the UDP return address is missing or stale.
- Fixed half-closed TCP connections holding relay slots indefinitely.

## v0.1.0

### 中文

- 在浏览器授权随包的 tsnet 节点，通过同一 tailnet 联机。
- 在房间内批准、改绑或撤销共享的 TCP 和 UDP 端口。
- 选择虚拟局域网模式后，可通过游戏内的局域网发现或虚拟 IP 直连。

### English

- Authorize the bundled tsnet node in a browser to play on the same tailnet.
- Approve, remap and revoke shared TCP and UDP ports in a room.
- Use in-game discovery or connect directly to a virtual IP in virtual LAN mode.
