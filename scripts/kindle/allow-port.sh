#!/bin/sh
# 在 Kindle 自带的防火墙上放行一个 TCP 入站端口：allow-port.sh <端口>
# 固件默认丢弃 Wi‑Fi 上的入站连接（症状：ARP 能解析，但 ping、TCP 都超时）。
# 规则只在内存里，重启后消失；不改系统分区。幂等：规则已存在就不重复添加。
set -u
port="$1"
iptables -C INPUT -p tcp --dport "$port" -j ACCEPT 2>/dev/null ||
	iptables -I INPUT -p tcp --dport "$port" -j ACCEPT
