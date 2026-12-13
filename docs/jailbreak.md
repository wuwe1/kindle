# 越狱

## 方法选择

依据 kindlemodding.org 的 Jailbreaking Wizard。它的页面靠 JS 渲染，所以直接读源码
（[`static/jailbreakFinder.js`](https://github.com/KindleModding/kindlemodding.github.io/blob/main/static/jailbreakFinder.js)、
`jailbreaks.json`、`kindles.json`），再用 Node 按 `fillResults()` 的同一套逻辑跑：

```
输入：model=KOA3, firmware=5.16.21.0.2
输出：[ 'SpiderCat', 'Nosebleed', 'Sanctuary', 'WinterBreak' ]   （2026-12-04）
```

向导取第一个，所以用 **SpiderCat**（固件范围 5.16.3–5.19.5，不需要注册账号，需要 Wi‑Fi）。
如果失败，按顺序改用 Nosebleed（5.16.4–5.18.6）、Sanctuary（5.16.4–5.18.3）、WinterBreak（≤5.18.0.2，需要注册账号）。

## SpiderCat 操作记录（2026-12-04）

1. 备份整个 USB 存储到 Mac（不进仓库，里面有个人数据），用 `diff -rq` 核对一致。
2. 把 `spidercat.azw3` 放进 `documents/`。
   - 来源：`https://kindlemodding.org/spidercat/spidercat.azw3`（网站没有给校验值）
   - 大小 484178 字节，SHA-256 `3e2e39221cae9e44385d4069aa57a1d5e539b176f831f24e740b158daa72294b`
3. `scripts/fill-disk.sh /Volumes/Kindle 70`：填满存储，只留约 70MB，阻止 OTA 下载。
4. 推出设备 → 关闭飞行模式、连 Wi‑Fi → 打开 SpiderCat 这本书 → 等文字滚动，出现 "Restarting Kindle" 后设备重启。
   - 中途弹出 "application error" 可以忽略
   - 结尾出现 `abort:no-firm`，说明型号或固件不支持，改用备选方法
5. 越狱后：删除 `fill_disk/`，再检查根目录有没有 `update*.bin` / `*.partial`。按网站说明，SpiderCat 已经自动阻止了 OTA。

## 越狱后

参考 https://kindlemodding.org/jailbreaking/whats-next/ ：越狱时已经预装了包管理器 KPM。
接下来要装 SSH，开发时用，方案见 docs/ssh.md（Jobman）。

## 结果（2026-12-04）

越狱成功。证据：

- `documents/JAILBROKEN.txt`：`You are jailbroken! (jb.sh v2.6.0) … SpiderCat Jailbreak by sparklerfish`
- 根目录的 `privesc_marker.txt`：`jb.so constructor: uid=0 euid=0`，说明已经提权到 root
- 固件仍是 `5.16.21.0.2`，根目录没有 `update*.bin`
- 越狱过程中装好了 `libkh/bin/fbink`：`ELF 32-bit LSB executable, ARM, EABI5 … interpreter /lib/ld-linux-armhf.so.3`，所以这台是 **armhf（kindlehf）** 环境

`fill_disk/` 暂时保留：要等 SSH 上去亲自确认 OTA 已被屏蔽之后再删（见 docs/ssh.md）。
