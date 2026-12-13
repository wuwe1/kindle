# SSH

## 方案：Jobman

kindlemodding.org 推荐的越狱管理工具是 [Jobman](https://github.com/KindleTweaks/Jobman)，放在官方 KPM 源里。
它可以开 USB SSH、开关 OTA 屏蔽，还有恢复模式。**没有 Wi‑Fi SSH**（实测界面里没有这个选项；源码里 dropbear 也只绑定 `usb0`）。它的测试列表里有 `5.18.2.1.1 KOA3`。
（KUAL 在新固件上已经不能用了，见 https://kindlemodding.org/jailbreaking/whats-next/installing-homebrew.html ）

安装方法：在 Kindle 的搜索栏里依次输入 `;kpm update`、`;kpm install jobman`，需要联网。

## Jobman 的实现（读源码得到，src/main.rs）

**SSH**：用的是 Jobman 自带的 dropbear（`/mnt/us/jobman/bin/dropbearmulti`）。
- 配置文件：`/mnt/us/jobman/ssh/etc/config.toml`（从 USB 存储看是 `jobman/ssh/etc/config.toml`），默认值：
  - `KINDLE_IP = "192.168.15.244"`，`PORT = 22`
  - `PASSWORD = "kindle"`，`ALLOW_PASSWORD_LOGIN = true`（改成 false 就只能用公钥登录，对应 dropbear 的 `-s` 参数）
- 公钥：`jobman/ssh/etc/dropbear/authorized_keys`
- USB SSH 的实现：`lipc-set-prop volumd useUsbForNetwork 1`，把 USB 从大容量存储切换成网络模式；接着 `ifconfig usb0 <KINDLE_IP>`，最后启动 dropbear 并绑定到 `usb0`。
  **开启 USB SSH 后 Mac 上就看不到 Kindle 磁盘了**，要在 Jobman 里关掉 USB SSH 才能恢复。

**OTA 屏蔽**：把 `/usr/bin/otaupd`、`/usr/bin/otav3` 改名为 `.bck`，再用 `chattr +i` 锁住。
判断条件：`/usr/bin/otav3` 不存在，就是已屏蔽。用 SSH 验证：

```sh
ls -l /usr/bin/ota*   # 应该只剩 otaupd.bck、otav3.bck
lsattr /usr/bin/ota*  # 应该带 i 属性
```

## 对开发的参考

Jobman 本身就是 Rust 加 [slint-kindle-backend](https://github.com/sverrejb/slint-kindle-backend) 写的，
编译目标是 `armv7-unknown-linux-musleabihf`（用 cargo-zigbuild），并且提供带 koxtoolchain 的 Nix flake devShell。可以参考它来搭我们的工具链。

## 实测（2026-12-04）

1. Mac 连着大容量存储时，把 `~/.ssh/id_ed25519.pub` 写进 `jobman/ssh/etc/dropbear/authorized_keys`。
2. 在 Jobman 里点 Enable USB SSH。Mac 上多出一块网卡：`networksetup` 显示的硬件端口名是 **"RNDIS/Ethernet Gadget"**，设备名 `en11`（这个编号可能变）。它只拿到 169.254 的自动地址。
3. 给 Mac 这块网卡设手动 IP：`networksetup -setmanual "RNDIS/Ethernet Gadget" 192.168.15.201 255.255.255.0`。
   这个设置按服务名保存，以后重新插上也会生效。恢复方法：`networksetup -setdhcp "RNDIS/Ethernet Gadget"`。
4. `ssh root@192.168.15.244`，公钥登录成功。
5. OTA 已屏蔽：`/usr/bin/otaupd`、`/usr/bin/otav3` 不存在，只有 `.bck` 文件。
   这些文件**没有** `chattr +i` 属性。SpiderCat 只改了名，没有像 Jobman 那样上锁。
6. 确认屏蔽后才删了 `/mnt/us/fill_disk`。
7. `config.toml` 已改成 `ALLOW_PASSWORD_LOGIN = false`。**还没生效**：在 Jobman 里重新点 Enable 时，最早那个 dropbear（启动参数带 `-Y` 密码）一直没退出。
   要在 Jobman 里先 Disable 再 Enable，或者重启设备，才会生效。验证方法：`ps` 里 dropbear 的参数应该带 `-s`、不带 `-Y`。

## 排障

- **SSH 报 `Connection reset by peer`，ping 不通**：先看 `ifconfig -l` 里还有没有 RNDIS 网卡。
  Kindle 进入屏保或休眠后，USB 网络会断开，网卡也随之消失。这时发往 192.168.15.244 的流量会走 VPN/代理的 `utun`，
  由那边接下连接再重置，所以 `nc -z` 显示端口开着，其实是假象。解决：唤醒 Kindle，在 Jobman 里重新 Enable USB SSH。
- **程序报 `独占 /dev/input/event8 … 失败：Resource busy`**：Jobman 的进程还在后台，它独占着触摸屏。
  在界面上"退出"Jobman 后它的进程可能还在，需要 `kill -TERM $(pidof jobman)`。dropbear 的父进程是 init，不受影响。

## Wi‑Fi SSH（自己开的，不用 Jobman）

`scripts/kindle/sshd.sh`：用 Jobman 的 dropbear，在所有网卡的 **2222** 端口开 SSH，`-s` 只允许公钥（同一份 authorized_keys 和主机密钥），并用 `allow-port.sh` 在防火墙上放行。
在 `~/.ssh/config` 里配一个 `Host kindle-wifi`。部署默认走它：`scripts/deploy.sh`（走 USB：`KINDLE_SSH=kindle scripts/deploy.sh …`）。

实测要点：
- **固件防火墙**：`iptables` INPUT 默认 `DROP`，`wlan0` 只放行已建立的连接，`usb0` 全部放行。症状是 ARP 能解析、ping 和 TCP 都超时。
- Jobman 在界面上 Disable USB SSH **不会**结束已启动的 dropbear（它最早那个带 `-Y` 的进程一直在）；我们的 2222 也不受影响。
- 主机密钥和 USB 时相同，首次通过 Wi‑Fi 连接时可对照 known_hosts 里 USB 地址的条目确认。
- Kindle 要先连上你的 Wi‑Fi（设置 → Wi‑Fi 网络），且与 Mac 在同一网段；访客网络通常禁止设备互访。
- 重启后 sshd、防火墙规则、kdisplay 都会消失（开机自启动待做）。
